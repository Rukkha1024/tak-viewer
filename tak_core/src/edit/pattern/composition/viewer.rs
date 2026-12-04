//! Automatic reference selection from b0_bench/arms.py and the N11 viewer wrapper.
use super::{archived_geometry, Metadata};
use crate::edit::pattern::{finite, rows::Rows, Gap, Packet, Point, MISSING};
use std::cmp::{Ordering, Reverse};
use std::ops::Range;

#[derive(Clone, Copy)]
struct Donor<'a> {
    track: usize,
    tier: usize,
    absent_at_anchors: usize,
    coverage: f64,
    median: f32,
    deviation: f32,
    uid: &'a str,
}

impl Donor<'_> {
    fn compare(&self, other: &Self) -> Ordering {
        self.tier
            .cmp(&other.tier)
            .then(self.absent_at_anchors.cmp(&other.absent_at_anchors))
            .then(other.coverage.total_cmp(&self.coverage))
            .then(self.median.total_cmp(&other.median))
            .then(self.deviation.total_cmp(&other.deviation))
            .then(self.uid.cmp(other.uid))
    }
}

fn median(values: &mut [f32]) -> f32 {
    values.sort_unstable_by(f32::total_cmp);
    let half = values.len() / 2;
    if values.len() % 2 == 0 {
        (values[half - 1] + values[half]) / 2.0
    } else {
        values[half]
    }
}

fn donors<'a>(p: &Packet, m: &'a Metadata<'_>, rows: &[Rows], g: Gap) -> Vec<Donor<'a>> {
    let segment = m.segments[g.track].as_deref();
    let mut ranked: Vec<_> = (0..p.tracks())
        .filter(|&track| track != g.track && !m.names[track].is_empty() && !rows[track].is_empty())
        .map(|track| {
            let donor = m.segments[track].as_deref();
            let tier = match (segment, donor) {
                (Some(a), Some(b)) if a == b => 0,
                (Some(a), Some(b))
                    if m.links.iter().any(|[left, right]| {
                        (left == a && right == b) || (left == b && right == a)
                    }) =>
                {
                    1
                }
                _ => 2,
            };
            let count = rows[track]
                .runs()
                .iter()
                .map(|r| r.end.min(g.stop).saturating_sub(r.start.max(g.first)))
                .sum::<usize>();
            let overlap = rows[g.track].overlap(&rows[track]);
            let stride = overlap.len().div_ceil(128).max(1);
            let samples = overlap.sampled(overlap.len().div_ceil(stride), |i| i * stride);
            let mut distances: Vec<_> = samples
                .into_iter()
                .map(|frame| {
                    let a = p.at(frame, track).map(|v| v as f32);
                    let b = p.at(frame, g.track).map(|v| v as f32);
                    let [x, y, z] = std::array::from_fn(|i| a[i] - b[i]);
                    (x * x + y * y + z * z).sqrt()
                })
                .collect();
            let (middle, deviation) = if distances.is_empty() {
                (f32::INFINITY, f32::INFINITY)
            } else {
                let middle = median(&mut distances);
                for distance in &mut distances {
                    *distance = (*distance - middle).abs();
                }
                (middle, median(&mut distances))
            };
            Donor {
                track,
                tier,
                uid: &m.uids[track],
                absent_at_anchors: [g.first - 1, g.stop]
                    .into_iter()
                    .filter(|&f| !rows[track].contains(f))
                    .count(),
                coverage: count as f64 / g.len() as f64,
                median: middle,
                deviation,
            }
        })
        .collect();
    ranked.sort_by(Donor::compare);
    if let Some(best) = ranked.first() {
        let ceiling = best.tier.max(1);
        ranked.retain(|d| d.tier <= ceiling);
    }
    ranked.truncate(6);
    ranked
}

fn combinations(count: usize, size: usize) -> Vec<Vec<usize>> {
    fn visit(
        count: usize,
        size: usize,
        next: usize,
        path: &mut Vec<usize>,
        out: &mut Vec<Vec<usize>>,
    ) {
        if path.len() == size {
            out.push(path.clone());
            return;
        }
        for i in next..=count - (size - path.len()) {
            path.push(i);
            visit(count, size, i + 1, path, out);
            path.pop();
        }
    }
    let mut out = Vec::new();
    if size <= count {
        visit(count, size, 0, &mut Vec::new(), &mut out);
    }
    out
}

fn has_rank(points: &[Point]) -> bool {
    // One-sided Jacobi on the centered 3- or 4-point cloud preserves a
    // small second singular value without squaring its condition number.
    let mut cols = [[0.0; 4]; 3];
    for (axis, col) in cols.iter_mut().enumerate() {
        let mean = points.iter().map(|p| p[axis]).sum::<f64>() / points.len() as f64;
        for (value, point) in col.iter_mut().zip(points) {
            *value = point[axis] - mean;
        }
    }
    let dot = |a: [f64; 4], b: [f64; 4]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    for _ in 0..16 {
        let mut changed = false;
        for (i, j) in [(0, 1), (0, 2), (1, 2)] {
            let (a, b) = (cols[i], cols[j]);
            let cross = dot(a, b);
            if cross.abs() <= f64::EPSILON * (dot(a, a) * dot(b, b)).sqrt() {
                continue;
            }
            let tau = (dot(b, b) - dot(a, a)) / (2.0 * cross);
            let tangent = tau.signum() / (tau.abs() + tau.hypot(1.0));
            let cosine = (1.0 + tangent * tangent).sqrt().recip();
            let sine = tangent * cosine;
            cols[i] = std::array::from_fn(|k| cosine * a[k] - sine * b[k]);
            cols[j] = std::array::from_fn(|k| sine * a[k] + cosine * b[k]);
            changed = true;
        }
        if !changed {
            break;
        }
    }
    cols.into_iter().filter(|&c| dot(c, c) > 1e-16).count() >= 2
}

struct Group {
    tracks: Vec<usize>,
    qualities: Vec<usize>,
    flank: usize,
    incomplete: bool,
    rank: usize,
    tier: usize,
    coverage: f64,
}

impl Group {
    fn compare(&self, other: &Self) -> Ordering {
        (self.flank, self.incomplete, Reverse(self.rank), self.tier)
            .cmp(&(
                other.flank,
                other.incomplete,
                Reverse(other.rank),
                other.tier,
            ))
            .then(other.coverage.total_cmp(&self.coverage))
            // The first six donors are already sorted by their complete quality tuple.
            .then(self.qualities.cmp(&other.qualities))
            .then(other.tracks.len().cmp(&self.tracks.len()))
    }
}

fn groups(p: &Packet, m: &Metadata<'_>, rows: &[Rows], g: Gap) -> Vec<Group> {
    let donors = donors(p, m, rows, g);
    let mut out = Vec::new();
    for size in 1..=4 {
        let mut pool: Vec<_> = combinations(donors.len(), size)
            .into_iter()
            .map(|qualities| {
                let mut tracks: Vec<_> = qualities.iter().map(|&i| donors[i].track).collect();
                let rank = if size < 3 {
                    2
                } else {
                    let clouds = [g.first - 1, g.stop]
                        .map(|frame| tracks.iter().map(|&t| p.at(frame, t)).collect::<Vec<_>>());
                    if clouds.iter().flatten().all(|&point| finite(point)) {
                        clouds.iter().filter(|cloud| has_rank(cloud)).count()
                    } else {
                        0
                    }
                };
                tracks.sort_by(|&a, &b| m.uids[a].cmp(&m.uids[b]));
                let flank = qualities.iter().map(|&i| donors[i].absent_at_anchors).sum();
                let tier = qualities.iter().map(|&i| donors[i].tier).sum();
                let coverage = qualities.iter().map(|&i| donors[i].coverage).sum();
                let incomplete = qualities
                    .iter()
                    .filter(|&&i| donors[i].coverage == 1.0)
                    .count()
                    < size.min(3);
                Group {
                    tracks,
                    qualities,
                    flank,
                    incomplete,
                    rank,
                    tier,
                    coverage,
                }
            })
            .collect();
        pool.sort_by(Group::compare);
        out.extend(pool.into_iter().take(4));
    }
    out.sort_by(Group::compare);
    out
}

fn room(rows: &Rows, g: Gap, bounds: &Range<usize>, fps: f64) -> Vec<Gap> {
    for size in [
        g.len(),
        g.len()
            .min(((0.30 * fps).round_ties_even() as usize).max(1)),
        g.len().min(5),
        1,
    ] {
        let left = rows
            .runs()
            .iter()
            .rev()
            .map(|r| (r.start, r.end.min(bounds.start)))
            .find(|&(start, end)| end.saturating_sub(start) >= size + 2)
            .map(|(_, end)| end - size - 1);
        let right = rows
            .runs()
            .iter()
            .map(|r| (r.start.max(bounds.end), r.end))
            .find(|&(start, end)| end.saturating_sub(start) >= size + 2)
            .map(|(start, _)| start + 1);
        if left.is_some() || right.is_some() {
            return left
                .into_iter()
                .chain(right)
                .map(|first| Gap {
                    track: g.track,
                    first,
                    stop: first + size,
                })
                .collect();
        }
    }
    Vec::new()
}

fn place(p: &Packet, g: Gap, refs: &[usize]) -> Option<Vec<Point>> {
    if refs.is_empty() {
        return None;
    }
    let left = g.first - 1;
    let right = g.stop;
    let ltarget = p.at(left, g.track);
    let rtarget = p.at(right, g.track);
    if !finite(ltarget) || !finite(rtarget) {
        return None;
    }
    let mut out = Vec::with_capacity(g.len());
    for frame in g.first..g.stop {
        let (mut l, mut c, mut r) = ([[0.0; 3]; 4], [[0.0; 3]; 4], [[0.0; 3]; 4]);
        let mut count = 0;
        for &track in refs {
            let [a, b, d] = [left, frame, right].map(|f| p.at(f, track));
            if [a, b, d].into_iter().all(finite) {
                (l[count], c[count], r[count]) = (a, b, d);
                count += 1;
            }
        }
        if count < refs.len().min(3) {
            return None;
        }
        let weight = (frame - left) as f64 / (right - left) as f64;
        let point = if refs.len() == 2 {
            archived_geometry::twist_predict(
                &l[..count],
                &c[..count],
                &r[..count],
                ltarget,
                rtarget,
                weight,
            )
            .ok()?
        } else {
            let (left, right) = if refs.len() == 1 {
                (
                    std::array::from_fn(|i| ltarget[i] + c[0][i] - l[0][i]),
                    std::array::from_fn(|i| rtarget[i] + c[0][i] - r[0][i]),
                )
            } else {
                (
                    archived_geometry::rigid_predict(&l[..count], &c[..count], ltarget).ok()?,
                    archived_geometry::rigid_predict(&r[..count], &c[..count], rtarget).ok()?,
                )
            };
            std::array::from_fn(|i| left[i] + weight * (right[i] - left[i]))
        }
        .map(|x| x as f32 as f64);
        if !finite(point) {
            return None;
        }
        out.push(point);
    }
    Some(out)
}

fn select(p: &Packet, m: &Metadata<'_>, rows: &[Rows], g: Gap) -> Vec<usize> {
    let rooms = room(&rows[g.track], g, &m.range, p.fps);
    let candidates = groups(p, m, rows, g);
    if rooms.is_empty() {
        return candidates
            .into_iter()
            .next()
            .map_or_else(Vec::new, |g| g.tracks);
    }
    let score = |group: &Group| {
        let (mut good, mut count, mut sum) = (0, 0, 0.0);
        for &trial in &rooms {
            if let Some(points) = place(p, trial, &group.tracks) {
                for (frame, point) in (trial.first..trial.stop).zip(points) {
                    let error = crate::edit::pattern::math::norm(crate::edit::pattern::math::sub(
                        point,
                        p.at(frame, trial.track),
                    ));
                    good += usize::from(error <= 0.020);
                    count += 1;
                    sum += error;
                }
            }
        }
        (
            Reverse(good),
            Reverse(count),
            if count > 0 {
                sum / count as f64
            } else {
                f64::INFINITY
            },
        )
    };
    candidates
        .into_iter()
        .map(|g| (score(&g), g.tracks))
        .min_by(|a, b| {
            (a.0 .0, a.0 .1)
                .cmp(&(b.0 .0, b.0 .1))
                .then(a.0 .2.total_cmp(&b.0 .2))
                .then_with(|| {
                    a.1.iter()
                        .map(|&i| &m.uids[i])
                        .cmp(b.1.iter().map(|&i| &m.uids[i]))
                })
        })
        .map_or_else(Vec::new, |(_, tracks)| tracks)
}

pub(super) fn predict(
    p: &Packet,
    m: &Metadata<'_>,
    rows: &[Rows],
    width: usize,
) -> super::ArchivedViewer {
    let mut output = super::ArchivedViewer {
        xyz: Vec::new(),
        references: Vec::new(),
    };
    let results = crate::par::par_map_at_most(&p.gaps, width, |&gap| {
        let interior = !m.names[gap.track].is_empty() && gap.first > 0 && gap.stop < p.frames;
        let refs = interior.then(|| select(p, m, rows, gap));
        let points = refs
            .as_ref()
            .filter(|_| m.range.start <= gap.first && gap.stop <= m.range.end)
            .and_then(|refs| place(p, gap, refs));
        (refs, points)
    });
    for (gap, (refs, points)) in p.gaps.iter().zip(results) {
        if let Some(points) = points {
            output.xyz.extend(points);
        } else {
            output.xyz.resize(output.xyz.len() + gap.len(), MISSING);
        }
        output.references.push(refs);
    }
    output
}
