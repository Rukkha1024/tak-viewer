//! N14 final distance and motion guard, using only measured observations.
use super::{quantile, Metadata};
use crate::edit::pattern::{
    finite,
    long::names::{DECLARATION, MARKERS},
    math::{add, cross, dot, norm, scale, sub},
    rows::Rows,
    Gap, Kind, Packet, Point,
};
use std::cmp::Reverse;

const MIN_PAIRS: usize = 16;
const DONOR_LIMIT: usize = 6;
const MARGIN: f64 = 0.025;
const REPAIR_EXCESS: f64 = 0.400;
const PROJECTION_SWEEPS: usize = 3;
const POSE_SAMPLES: usize = 48;
const EDGE_WARNING_MM: f64 = 100.0;
const LOWER: &str = "Conventional Lower Body (16)";
const LOWER_NAMES: [&str; 16] = [
    "LASI", "RASI", "LPSI", "RPSI", "LTHI", "RTHI", "LKNE", "RKNE", "LTIB", "RTIB", "LANK", "RANK",
    "LHEE", "RHEE", "LTOE", "RTOE",
];

pub struct Guarded {
    pub xyz: Vec<Point>,
    pub bound_broken: Vec<bool>,
    pub motion_broken: Vec<bool>,
    pub hard_to_trust: Vec<bool>,
}

pub(super) fn bones(p: &Packet, meta: &Metadata<'_>) -> Vec<Option<&'static str>> {
    let full = meta.declaration == Some(DECLARATION);
    let lower = meta.declaration == Some(LOWER);
    let mut names = p
        .kinds
        .iter()
        .zip(meta.set_names)
        .filter(|(kind, _)| **kind == Kind::Set)
        .map(|(_, name)| name.as_deref().unwrap_or(""))
        .collect::<Vec<_>>();
    names.sort_unstable();
    let supported = if full {
        let mut expected = MARKERS.map(|m| m.0);
        expected.sort_unstable();
        names == expected
    } else if lower {
        let mut expected = LOWER_NAMES;
        expected.sort_unstable();
        names == expected
    } else {
        false
    };
    p.kinds
        .iter()
        .zip(meta.set_names)
        .map(|(kind, name)| {
            if !supported || *kind != Kind::Set {
                return None;
            }
            let name = name.as_deref()?;
            MARKERS.iter().find(|m| m.0 == name).map(|m| m.1)
        })
        .collect()
}

#[derive(Clone, Copy)]
struct Pair {
    track: usize,
    low: f64,
    high: f64,
    throughout: bool,
}

pub(super) struct Geometry {
    pairs: Vec<Pair>,
    selected: Vec<Pair>,
}

pub(in crate::edit) struct PairExtrema {
    pairs: Vec<Option<(f64, f64)>>,
}

impl PairExtrema {
    pub(in crate::edit::pattern) fn prepare(
        p: &Packet,
        rows: &[Rows],
        previous: Option<(&Self, &[bool])>,
    ) -> Self {
        let mut pairs = Vec::with_capacity(p.tracks() * (p.tracks() - 1) / 2);
        for hi in 0..p.tracks() {
            for lo in 0..hi {
                let bounds = match previous {
                    Some((old, unchanged)) if unchanged[hi] && unchanged[lo] => old.get(hi, lo),
                    _ if p.kinds[hi] != Kind::Unlabeled && p.kinds[lo] != Kind::Unlabeled => {
                        pair_extrema(p, rows, hi, lo)
                    }
                    _ => None,
                };
                pairs.push(bounds);
            }
        }
        Self { pairs }
    }

    pub(in crate::edit) fn bytes(&self) -> usize {
        self.pairs.capacity() * std::mem::size_of::<Option<(f64, f64)>>()
    }

    fn get(&self, a: usize, b: usize) -> Option<(f64, f64)> {
        let (hi, lo) = (a.max(b), a.min(b));
        self.pairs[hi * (hi - 1) / 2 + lo]
    }
}

fn pair_extrema(p: &Packet, rows: &[Rows], a: usize, b: usize) -> Option<(f64, f64)> {
    let both = rows[a].overlap(&rows[b]);
    if both.len() < MIN_PAIRS {
        return None;
    }
    let (mut low, mut high) = (f64::INFINITY, 0.0_f64);
    for frame in both.runs().iter().flat_map(|range| range.clone()) {
        let distance = norm(sub(p.at(frame, a), p.at(frame, b)));
        low = low.min(distance);
        high = high.max(distance);
    }
    Some((low, high))
}

pub(super) fn geometry(
    p: &Packet,
    m: &Metadata<'_>,
    rows: &[Rows],
    g: Gap,
    bones: &[Option<&str>],
    cache: Option<&PairExtrema>,
) -> Geometry {
    let anatomical = bones[g.track].is_some();
    let mut pairs = Vec::new();
    for donor in 0..p.tracks() {
        if donor == g.track
            || p.kinds[donor] == Kind::Unlabeled
            || (anatomical && p.kinds[donor] != Kind::Set)
            || !rows[donor].intersects(g.first..g.stop)
        {
            continue;
        }
        let bounds = match cache {
            Some(cache) => cache.get(g.track, donor),
            None => pair_extrema(p, rows, g.track, donor),
        };
        let Some((low, high)) = bounds else {
            continue;
        };
        let throughout = rows[donor]
            .runs()
            .iter()
            .any(|r| r.start <= g.first && r.end >= g.stop);
        pairs.push(Pair {
            track: donor,
            low,
            high,
            throughout,
        });
    }
    let mut selected = pairs.clone();
    selected.sort_by(|a, b| {
        Reverse(a.throughout)
            .cmp(&Reverse(b.throughout))
            .then((a.high - a.low).total_cmp(&(b.high - b.low)))
            .then(a.high.total_cmp(&b.high))
            .then(m.uids[a.track].cmp(&m.uids[b.track]))
    });
    selected.truncate(DONOR_LIMIT);
    Geometry { pairs, selected }
}

struct Shell {
    center: Point,
    low: f64,
    high: f64,
}

impl Geometry {
    pub(super) fn donors(&self) -> impl Iterator<Item = usize> + '_ {
        self.selected.iter().map(|p| p.track)
    }

    pub(super) fn violation(&self, p: &Packet, frame: usize, point: Point) -> f64 {
        self.selected
            .iter()
            .map(|pair| {
                let distance = norm(sub(point, p.at(frame, pair.track)));
                ((pair.low - MARGIN).max(0.0) - distance).max(distance - (pair.high + MARGIN))
            })
            .fold(0.0, f64::max)
    }

    fn shells(&self, p: &Packet, frame: usize, out: &mut Vec<Shell>) {
        out.clear();
        out.extend(self.selected.iter().filter_map(|pair| {
            let center = p.at(frame, pair.track);
            finite(center).then_some(Shell {
                center,
                low: (pair.low - MARGIN).max(0.0),
                high: pair.high + MARGIN,
            })
        }));
    }
}

fn exceed(point: Point, shells: &[Shell]) -> f64 {
    if !finite(point) {
        return 0.0;
    }
    shells
        .iter()
        .map(|s| {
            let d = norm(sub(point, s.center));
            (s.low - d).max(d - s.high)
        })
        .fold(0.0, f64::max)
}

fn float32(point: Point) -> Point {
    point.map(|x| x as f32 as f64)
}

fn project(point: Point, shells: &[Shell]) -> Point {
    let (mut best, mut working) = (point, point);
    let mut cost = exceed(best, shells);
    for _ in 0..PROJECTION_SWEEPS {
        for s in shells {
            let delta = sub(working, s.center);
            let length = norm(delta);
            let next = length.clamp(s.low, s.high);
            if length != next {
                let direction = if length == 0.0 {
                    [0.0; 3]
                } else {
                    delta.map(|x| x / length)
                };
                working = add(s.center, scale(direction, next));
            }
        }
        let candidate = float32(working);
        let score = exceed(candidate, shells);
        if score < cost {
            best = candidate;
            cost = score;
        }
    }
    best
}

fn axes(p: &Packet, frame: usize, tracks: [usize; 3]) -> Option<(Point, [Point; 3])> {
    let [a, b, c] = tracks.map(|t| p.at(frame, t));
    let u = sub(b, a);
    let z = cross(u, sub(c, a));
    let (edge, normal) = (norm(u), norm(z));
    if !(edge > 1e-5 && normal > 1e-6) {
        return None;
    }
    let u = u.map(|x| x / edge);
    let z = z.map(|x| x / normal);
    let v = cross(z, u);
    Some((a, [u, v, z]))
}

struct Carry {
    tracks: [usize; 3],
    local: Point,
}

fn poses(
    p: &Packet,
    m: &Metadata<'_>,
    rows: &[Rows],
    g: Gap,
    geom: &Geometry,
    bones: &[Option<&str>],
) -> Vec<Carry> {
    if p.kinds[g.track] != Kind::Set || geom.selected.is_empty() {
        return Vec::new();
    }
    let mut ordered = geom.pairs.clone();
    ordered.sort_by(|a, b| {
        a.high
            .total_cmp(&b.high)
            .then(m.uids[a.track].cmp(&m.uids[b.track]))
    });
    let mut visited = Vec::new();
    let mut result = Vec::new();
    for pair in &ordered {
        let Some(bone) = bones[pair.track] else {
            continue;
        };
        if visited.contains(&bone) {
            continue;
        }
        visited.push(bone);
        let refs: Vec<_> = ordered
            .iter()
            .filter(|p| bones[p.track] == Some(bone))
            .take(3)
            .map(|p| p.track)
            .collect();
        let Ok(tracks): Result<[usize; 3], _> = refs.try_into() else {
            continue;
        };
        let overlap = tracks
            .iter()
            .fold(rows[g.track].clone(), |seen, &i| seen.overlap(&rows[i]));
        if overlap.len() < MIN_PAIRS {
            continue;
        }
        let mut locals = [Vec::new(), Vec::new(), Vec::new()];
        for frame in overlap.linspace(POSE_SAMPLES) {
            if let Some((origin, axes)) = axes(p, frame, tracks) {
                let offset = sub(p.at(frame, g.track), origin);
                for (values, axis) in locals.iter_mut().zip(axes) {
                    values.push(dot(axis, offset));
                }
            }
        }
        if locals[0].len() >= 3 {
            result.push(Carry {
                tracks,
                local: locals.each_mut().map(|v| quantile(v, 0.5)),
            });
        }
    }
    result
}

fn motion(p: &Packet, g: Gap, seen: &Rows, before: &[Point], after: &[Point], flags: &mut [bool]) {
    if p.kinds[g.track] != Kind::Set {
        return;
    }
    let speed = seen
        .runs()
        .iter()
        .flat_map(|r| r.start + 1..r.end)
        .map(|f| norm(sub(p.at(f, g.track), p.at(f - 1, g.track))))
        .reduce(f64::max)
        .unwrap_or(f64::NAN);
    let left = seen.before(g.first, 1).into_iter().next();
    let right = seen.after(g.stop, 1).into_iter().next();
    for points in [before, after] {
        for (i, &point) in points.iter().enumerate() {
            let frame = g.first + i;
            flags[i] |= (i > 0 && norm(sub(point, points[i - 1])) > speed)
                || [left, right].into_iter().flatten().any(|anchor| {
                    norm(sub(point, p.at(anchor, g.track))) > speed * frame.abs_diff(anchor) as f64
                });
        }
    }
}

pub(super) fn apply(
    p: &Packet,
    m: &Metadata<'_>,
    rows: &[Rows],
    proposal: &[Point],
    challengers: [&[Point]; 4],
    edge_risk: &[f64],
    cache: Option<&PairExtrema>,
) -> Guarded {
    let bones = bones(p, m);
    let mut result = Guarded {
        xyz: proposal.to_vec(),
        bound_broken: vec![false; proposal.len()],
        motion_broken: vec![false; proposal.len()],
        hard_to_trust: vec![false; proposal.len()],
    };
    let mut at = 0;
    let mut shells = Vec::with_capacity(DONOR_LIMIT);
    for &gap in &p.gaps {
        let geom = geometry(p, m, rows, gap, &bones, cache);
        let mut carry = None;
        for frame in gap.first..gap.stop {
            let index = at + frame - gap.first;
            geom.shells(p, frame, &mut shells);
            let point = proposal[index];
            let before = exceed(point, &shells);
            result.bound_broken[index] = before > 0.0;
            if before <= REPAIR_EXCESS {
                continue;
            }
            if let Some(replacement) = challengers
                .iter()
                .map(|a| a[index])
                .find(|&x| finite(x) && exceed(x, &shells) <= REPAIR_EXCESS)
            {
                result.xyz[index] = replacement;
                continue;
            }
            let poses = carry.get_or_insert_with(|| poses(p, m, rows, gap, &geom, &bones));
            let start = poses
                .iter()
                .find_map(|fit| {
                    let (origin, [u, v, z]) = axes(p, frame, fit.tracks)?;
                    let [a, b, c] = fit.local;
                    Some(float32(add(
                        origin,
                        add(add(scale(u, a), scale(v, b)), scale(z, c)),
                    )))
                })
                .unwrap_or(point);
            let candidate = project(start, &shells);
            if exceed(candidate, &shells) <= before {
                result.xyz[index] = candidate;
            }
        }
        let segment = at..at + gap.len();
        motion(
            p,
            gap,
            &rows[gap.track],
            &proposal[segment.clone()],
            &result.xyz[segment.clone()],
            &mut result.motion_broken[segment],
        );
        at += gap.len();
    }
    for (i, flag) in result.hard_to_trust.iter_mut().enumerate() {
        *flag = result.bound_broken[i]
            || result.motion_broken[i]
            || (finite(result.xyz[i]) && edge_risk[i] >= EDGE_WARNING_MM);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_additional_marker_with_a_set_name_has_no_bone() {
        let mut set_names: Vec<_> = MARKERS.iter().map(|m| Some(m.0.to_owned())).collect();
        set_names.push(Some("LKNE".into()));
        let mut kinds = vec![Kind::Set; 39];
        kinds.push(Kind::Additional);
        let p = Packet {
            points: Vec::new().into(),
            frames: 0,
            kinds,
            fps: 100.0,
            gaps: vec![],
            selected: vec![],
        };
        let m = Metadata {
            uids: &[],
            names: &[],
            segments: &[],
            links: &[],
            range: 0..0,
            declaration: Some(DECLARATION),
            set_names: &set_names,
        };
        let bones = bones(&p, &m);
        assert_eq!(bones[10], Some("L_thigh"));
        assert_eq!(bones[39], None);
    }
}
