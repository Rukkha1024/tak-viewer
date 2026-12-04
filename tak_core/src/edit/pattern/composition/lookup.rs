//! N07 same-file chain proposals and N13 chain discovery.
mod search;

use super::{guard, quantile, Metadata};
use crate::edit::pattern::{finite, long::DECLARATION, math::*, Mat3, Packet, Point, MISSING};
use std::collections::BTreeMap;

const LEG: &[&str] = &["THI", "KNE", "TIB", "ANK", "HEE", "TOE"];
const ARM: &[&str] = &["SHO", "UPA", "ELB", "FRM", "WRA", "WRB", "FIN"];
const MASKS: [&[&str]; 6] = [
    LEG,
    &["TIB", "ANK", "HEE", "TOE"],
    &["ANK", "HEE", "TOE"],
    &["UPA", "ELB", "FRM", "WRA", "WRB", "FIN"],
    &["FRM", "WRA", "WRB", "FIN"],
    &["FIN"],
];
const PARENTS: [&[&str]; 6] = [
    &["ASI", "PSI"],
    &["KNE"],
    &["KNE"],
    &["SHO"],
    &["ELB"],
    &["WRA", "WRB"],
];
const PAIRS: [&[(&str, &str)]; 6] = [
    &[
        ("THI", "KNE"),
        ("KNE", "TIB"),
        ("TIB", "ANK"),
        ("ANK", "HEE"),
        ("HEE", "TOE"),
    ],
    &[("TIB", "ANK"), ("ANK", "HEE"), ("HEE", "TOE")],
    &[("ANK", "HEE"), ("ANK", "TOE"), ("HEE", "TOE")],
    &[
        ("UPA", "ELB"),
        ("ELB", "FRM"),
        ("FRM", "WRA"),
        ("WRA", "WRB"),
        ("WRA", "FIN"),
        ("WRB", "FIN"),
    ],
    &[
        ("FRM", "WRA"),
        ("WRA", "WRB"),
        ("WRA", "FIN"),
        ("WRB", "FIN"),
    ],
    &[("WRA", "FIN"), ("WRB", "FIN")],
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Method {
    Pose,
    Phase,
    Ridge,
    Mirror,
    Constrained,
}

pub(super) struct Chain {
    pub family: usize,
    side: char,
    pub gaps: Vec<usize>,
    targets: Vec<usize>,
    pub first: usize,
    pub stop: usize,
}

impl Chain {
    fn other(&self) -> char {
        if self.side == 'L' {
            'R'
        } else {
            'L'
        }
    }

    pub(super) fn whole(&self, p: &Packet) -> bool {
        self.gaps
            .iter()
            .all(|&i| (p.gaps[i].first, p.gaps[i].stop) == (self.first, self.stop))
    }
}

pub(super) type Columns<'a> = BTreeMap<&'a str, usize>;

pub(super) fn columns<'a>(p: &Packet, m: &'a Metadata<'_>) -> Option<Columns<'a>> {
    if m.declaration != Some(DECLARATION) || guard::bones(p, m).iter().flatten().count() != 39 {
        return None;
    }
    Some(
        m.set_names
            .iter()
            .zip(&p.kinds)
            .enumerate()
            .filter_map(|(i, (name, kind))| {
                (*kind == crate::edit::pattern::Kind::Set).then(|| (name.as_deref().unwrap(), i))
            })
            .collect(),
    )
}

fn column(cols: &Columns<'_>, side: char, suffix: &str) -> usize {
    cols[format!("{side}{suffix}").as_str()]
}

pub(super) fn chains(p: &Packet, cols: &Columns<'_>) -> Vec<Chain> {
    let mut edges: Vec<_> = p
        .gaps
        .iter()
        .filter(|g| p.kinds[g.track] == crate::edit::pattern::Kind::Set)
        .flat_map(|g| [g.first, g.stop])
        .collect();
    edges.sort_unstable();
    edges.dedup();
    let mut recorded: Vec<Chain> = Vec::new();
    for edge in edges.windows(2) {
        let (first, stop) = (edge[0], edge[1]);
        for side in ['L', 'R'] {
            for families in [0..3, 3..6] {
                for family in families {
                    let targets: Vec<_> = MASKS[family]
                        .iter()
                        .map(|n| column(cols, side, n))
                        .collect();
                    let gaps: Option<Vec<_>> = targets
                        .iter()
                        .map(|&track| {
                            p.gaps.iter().rposition(|g| {
                                g.track == track && g.first <= first && g.stop >= stop
                            })
                        })
                        .collect();
                    let Some(gaps) = gaps else {
                        continue;
                    };
                    if let Some(previous) = recorded.iter_mut().rev().find(|x| {
                        x.family == family && x.side == side && x.gaps == gaps && x.stop == first
                    }) {
                        previous.stop = stop;
                    } else {
                        recorded.push(Chain {
                            family,
                            side,
                            gaps,
                            targets,
                            first,
                            stop,
                        });
                    }
                    break;
                }
            }
        }
    }
    recorded.retain(|c| (c.stop - c.first) as f64 >= 4.95 * p.fps);
    recorded
}

struct Frame {
    axes: Mat3,
    root: Point,
    opposite: Point,
    center: Point,
}

fn midpoint(a: Point, b: Point) -> Point {
    scale(add(a, b), 0.5)
}

fn unit(p: Point) -> Point {
    let n = norm(p);
    if n > 1e-5 {
        p.map(|x| x / n)
    } else {
        MISSING
    }
}

fn axis_rows(right: Point, forward: Point) -> Mat3 {
    let x = unit(right);
    let z = unit(cross(x, forward));
    [x, cross(z, x), z]
}

fn setup(p: &Packet, cols: &Columns<'_>, chain: &Chain) -> Vec<Frame> {
    let indices = ["LASI", "LPSI", "RASI", "RPSI", "LSHO", "RSHO"].map(|name| cols[name]);
    let roots = [chain.side, chain.other()].map(|side| {
        PARENTS[chain.family]
            .iter()
            .map(|n| column(cols, side, n))
            .collect::<Vec<_>>()
    });
    (0..p.frames)
        .map(|f| {
            let [la, lp, ra, rp, left, right] = indices.map(|i| p.at(f, i));
            let (hip_l, hip_r) = (midpoint(la, lp), midpoint(ra, rp));
            let center = midpoint(hip_l, hip_r);
            let mut axes = axis_rows(sub(hip_r, hip_l), sub(midpoint(la, ra), midpoint(lp, rp)));
            if chain.family >= 3 {
                let thorax = axis_rows(sub(right, left), sub(center, midpoint(left, right)));
                if thorax.iter().all(|&row| finite(row)) {
                    axes = thorax;
                }
            }
            let [root, opposite] = roots.each_ref().map(|indices| {
                scale(
                    indices.iter().map(|&i| p.at(f, i)).fold([0.0; 3], add),
                    1.0 / indices.len() as f64,
                )
            });
            Frame {
                axes,
                root,
                opposite,
                center,
            }
        })
        .collect()
}

fn support(points: &[Point], frames: &[usize]) -> bool {
    frames.iter().filter(|&&f| finite(points[f])).count() * 100 >= frames.len() * 85
}

fn descriptor(
    p: &Packet,
    cols: &Columns<'_>,
    c: &Chain,
    frames: &[Frame],
    rec: &[usize],
    query: &[usize],
) -> Vec<Vec<f64>> {
    let body = if c.family < 3 { LEG } else { ARM };
    let mut groups = vec![
        body.iter()
            .map(|n| column(cols, c.side, n))
            .collect::<Vec<_>>(),
        body.iter()
            .map(|n| column(cols, c.other(), n))
            .collect::<Vec<_>>(),
        ["CLAV", "C7", "LSHO", "RSHO", "LASI", "RASI"]
            .map(|n| cols[n])
            .to_vec(),
    ];
    if c.family >= 3 {
        groups[2].extend([
            column(cols, c.side, "KNE"),
            column(cols, c.other(), "KNE"),
            column(cols, c.other(), "ANK"),
        ]);
    }
    let mut output = vec![Vec::new(); p.frames];
    let apply = |out: &mut [Vec<f64>], points: &[[f64; 3]], scale_floor: f64, weight: f64| {
        let stats = std::array::from_fn::<_, 3, _>(|i| {
            let mut x: Vec<_> = rec
                .iter()
                .map(|&f| points[f][i])
                .filter(|v| v.is_finite())
                .collect();
            let center = quantile(&mut x, 0.5);
            let span = quantile(&mut x, 0.75) - quantile(&mut x, 0.25);
            (center, span.max(scale_floor))
        });
        for (items, point) in out.iter_mut().zip(points) {
            items.extend(
                point
                    .iter()
                    .zip(stats)
                    .map(|(v, (center, span))| (v - center) / span * weight),
            );
        }
    };
    for (group, weight) in groups.into_iter().zip([1.35, 1.0, 0.65]) {
        let values: Vec<_> = group
            .into_iter()
            .filter(|track| !c.targets.contains(track))
            .filter_map(|track| {
                let points: Vec<_> = frames
                    .iter()
                    .enumerate()
                    .map(|(f, frame)| matvec(frame.axes, sub(p.at(f, track), frame.root)))
                    .collect();
                (support(&points, rec) && support(&points, query)).then_some(points)
            })
            .collect();
        let w = weight / (3.0 * values.len() as f64).sqrt();
        for points in &values {
            apply(&mut output, points, 0.020, w);
        }
    }
    let w = (p.fps * 0.10).round_ties_even().max(1.0) as usize;
    let speed: Vec<_> = frames
        .iter()
        .enumerate()
        .map(|(f, frame)| {
            let v = sub(
                frames[(f + w).min(frames.len() - 1)].center,
                frames[f.saturating_sub(w)].center,
            );
            matvec(frame.axes, v).map(|x| x * p.fps / (2 * w) as f64)
        })
        .collect();
    if support(&speed, rec) && support(&speed, query) {
        apply(&mut output, &speed, 0.20, 0.55);
    }
    output
}

fn evenly(items: &[usize], n: usize) -> Vec<usize> {
    if items.len() <= n {
        return items.to_vec();
    }
    let step = (items.len() - 1) as f64 / (n - 1) as f64;
    (0..n)
        .map(|k| {
            items[if k == n - 1 {
                items.len() - 1
            } else {
                (k as f64 * step) as usize
            }]
        })
        .collect()
}

fn limits(values: impl Iterator<Item = f64>, lower: f64, upper: f64) -> [f64; 2] {
    let mut values: Vec<_> = values.collect();
    [quantile(&mut values, lower), quantile(&mut values, upper)]
}

fn constrain(c: &Chain, change: &mut [Vec<Point>], local: &[Vec<Point>], seen: &[usize]) {
    if seen.len() < 12 {
        return;
    }
    let n = c.targets.len();
    let lengths: Vec<_> = (0..n)
        .map(|i| limits(seen.iter().map(|&f| norm(local[f][i])), 0.01, 0.99))
        .collect();
    let boxes: Vec<[[f64; 2]; 3]> = (0..n)
        .map(|i| {
            std::array::from_fn(|axis| limits(seen.iter().map(|&f| local[f][i][axis]), 0.01, 0.99))
        })
        .collect();
    let pairs: Vec<_> = PAIRS[c.family]
        .iter()
        .filter_map(|&(left, right)| {
            let i = MASKS[c.family].iter().position(|&n| n == left)?;
            let j = MASKS[c.family].iter().position(|&n| n == right)?;
            Some((
                i,
                j,
                limits(
                    seen.iter().map(|&f| norm(sub(local[f][j], local[f][i]))),
                    0.05,
                    0.95,
                ),
            ))
        })
        .collect();
    for row in change {
        for _ in 0..4 {
            for (i, x) in row.iter_mut().enumerate() {
                for (coordinate, [lo, hi]) in x.iter_mut().zip(boxes[i]) {
                    *coordinate = coordinate.clamp(lo - 0.012, hi + 0.012);
                }
                let [lo, hi] = lengths[i];
                let radius = norm(*x);
                *x = scale(*x, radius.clamp(lo, hi) / radius.max(1e-6));
            }
            for &(i, j, [lo, hi]) in &pairs {
                let d = sub(row[j], row[i]);
                let distance = norm(d);
                let correction =
                    scale(d, 0.5 * (1.0 - distance.clamp(lo, hi) / distance.max(1e-6)));
                row[i] = add(row[i], correction);
                row[j] = sub(row[j], correction);
            }
        }
    }
}

fn mirror(
    other: &[Vec<Point>],
    local: &[Vec<Point>],
    rec: &[usize],
    query: &[usize],
    fps: f64,
    width: usize,
) -> Vec<Vec<Point>> {
    let clean = |points: &[Point]| points.iter().all(|&point| finite(point));
    let period = fps.round_ties_even().max(1.0) as usize;
    let mut lags: Vec<_> = (0..35)
        .map(|i| {
            let value = if i == 34 {
                0.85
            } else {
                i as f64 * (1.70 / 34.0) - 0.85
            };
            (value * fps).round_ties_even() as isize
        })
        .collect();
    lags.dedup();
    let mut best = (f64::INFINITY, usize::MAX, 0, vec![[0.0; 3]; width]);
    for lag in lags {
        let mut groups = [Vec::new(), Vec::new()];
        for &f in rec {
            if let Some(q) = f
                .checked_add_signed(lag)
                .filter(|&q| q < other.len() && clean(&other[q]))
            {
                let d: Vec<_> = local[f]
                    .iter()
                    .zip(&other[q])
                    .map(|(&x, &y)| sub(x, y))
                    .collect();
                groups[f / period % 2].push(d);
            }
        }
        if groups.iter().any(|g| g.len() < 6) {
            continue;
        }
        let median = |items: &[Vec<Point>]| -> Vec<Point> {
            (0..width)
                .map(|i| {
                    std::array::from_fn(|axis| {
                        quantile(
                            &mut items.iter().map(|v| v[i][axis]).collect::<Vec<_>>(),
                            0.5,
                        )
                    })
                })
                .collect()
        };
        let offsets = groups.each_ref().map(|x| median(x));
        let mut errors: Vec<_> = groups
            .iter()
            .enumerate()
            .flat_map(|(i, group)| {
                let offset = &offsets[1 - i];
                group.iter().map(move |d| {
                    d.iter()
                        .zip(offset)
                        .map(|(&x, &z)| norm(sub(x, z)))
                        .fold(0.0, f64::max)
                })
            })
            .collect();
        let score =
            quantile(&mut errors, 0.9) + 0.06 * (1.0 - errors.len() as f64 / rec.len() as f64);
        if (score, lag.unsigned_abs(), lag) < (best.0, best.1, best.2) {
            let combined: Vec<_> = groups.into_iter().flatten().collect();
            best = (score, lag.unsigned_abs(), lag, median(&combined));
        }
    }
    query
        .iter()
        .map(|&f| {
            if let Some(q) = f.checked_add_signed(best.2).filter(|&q| q < other.len()) {
                other[q]
                    .iter()
                    .zip(&best.3)
                    .map(|(&a, &b)| add(a, b))
                    .collect()
            } else {
                vec![MISSING; width]
            }
        })
        .collect()
}

pub(super) fn synthesize(
    p: &Packet,
    cols: &Columns<'_>,
    chain: &Chain,
    all: bool,
    width: usize,
) -> Vec<(Method, Vec<Vec<Point>>)> {
    use Method::*;
    let frames = setup(p, cols, chain);
    let local: Vec<Vec<Point>> = frames
        .iter()
        .enumerate()
        .map(|(f, x)| {
            chain
                .targets
                .iter()
                .map(|&t| matvec(x.axes, sub(p.at(f, t), x.root)))
                .collect()
        })
        .collect();
    let complete = |points: &[Point]| points.iter().all(|&p| finite(p));
    let seen: Vec<_> = (0..p.frames).filter(|&f| complete(&local[f])).collect();
    let step = (p.fps / 35.0).round_ties_even().max(1.0) as usize;
    let rec = evenly(
        &seen.iter().copied().step_by(step).collect::<Vec<_>>(),
        3600,
    );
    let (a, b) = (chain.first, chain.stop);
    let mut query: Vec<_> = (a.saturating_sub(1)..(b + 1).min(p.frames))
        .step_by(step)
        .collect();
    query.extend([a, b - 1, if b < p.frames { b } else { b - 1 }]);
    query.sort_unstable();
    query.dedup();
    let mut proposals = Vec::new();
    if rec.len() >= 12 {
        let descriptors = descriptor(p, cols, chain, &frames, &rec, &query);
        if all {
            proposals.push((
                Pose,
                search::search(
                    &descriptors,
                    &local,
                    &rec,
                    &query,
                    p.fps,
                    false,
                    false,
                    width,
                )
                .0,
            ));
        }
        let (phase, ridge) =
            search::search(&descriptors, &local, &rec, &query, p.fps, true, true, width);
        proposals.push((Ridge, ridge));
        if all {
            let mut constrained = phase.clone();
            constrain(chain, &mut constrained, &local, &seen);
            proposals.push((Phase, phase));
            proposals.push((Constrained, constrained));
        }
    }
    if all || rec.len() < 12 {
        let targets: Vec<_> = MASKS[chain.family]
            .iter()
            .map(|n| column(cols, chain.other(), n))
            .collect();
        let reflected: Vec<_> = frames
            .iter()
            .enumerate()
            .map(|(f, x)| {
                targets
                    .iter()
                    .map(|&t| {
                        let [left, b, c] = matvec(x.axes, sub(p.at(f, t), x.opposite));
                        [-left, b, c]
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        proposals.push((
            Mirror,
            mirror(&reflected, &local, &rec, &query, p.fps, targets.len()),
        ));
    }
    for (_, poses) in &mut proposals {
        for edge in [a.checked_sub(1), (b < p.frames).then_some(b)]
            .into_iter()
            .flatten()
        {
            if !complete(&local[edge]) {
                continue;
            }
            let i = query.partition_point(|&f| f < edge);
            let correction: Vec<_> = local[edge]
                .iter()
                .zip(&poses[i])
                .map(|(&x, &y)| sub(x, y))
                .collect();
            if !complete(&correction) {
                continue;
            }
            for (&f, pose) in query.iter().zip(poses.iter_mut()) {
                let weight = (1.0 - f.abs_diff(edge) as f64 / (0.20 * p.fps))
                    .clamp(0.0, 1.0)
                    .powi(2);
                for (point, &delta) in pose.iter_mut().zip(&correction) {
                    *point = add(*point, scale(delta, weight));
                }
            }
        }
        *poses = search::resample(poses, &query, a, b, p.fps / step as f64);
        for (pose, frame) in poses.iter_mut().zip(&frames[a..b]) {
            for point in pose {
                *point =
                    add(frame.root, matvec(transpose(frame.axes), *point)).map(|v| v as f32 as f64);
            }
        }
    }
    proposals
}
