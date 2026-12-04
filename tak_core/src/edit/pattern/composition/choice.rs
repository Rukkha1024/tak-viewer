//! N16 whole-group evidence and N17 long-gap selection.
use super::{guard, quantile, Metadata};
use crate::edit::pattern::{
    finite,
    long::names::DECLARATION,
    math::{add, cross, dot, norm, scale, sub},
    rows::Rows,
    Gap, Kind, Packet, Point, MISSING,
};

// N16 keeps the two parents first, then takes the first occurrence of each
// recipe in family order. Current participates in the contest without a vote.
pub const RECIPES: [&str; 23] = [
    "current",
    "best",
    "k01",
    "geometry",
    "e1",
    "e1_rigid",
    "e1_local",
    "c1",
    "pose_kernel",
    "n02_astra",
    "n02_sol",
    "n02_triangle",
    "n02_first_triangle",
    "n02_best",
    "guarded",
    "routed",
    "n06",
    "n07_pose",
    "n07_phase",
    "n07_ridge",
    "n07_constrained",
    "n07_mirror",
    "viewer",
];
const FAMILIES: [&[usize]; 5] = [
    &[2, 3, 4, 5, 6, 7, 8],
    &[9, 10, 11, 12, 13],
    &[14, 15, 16, 1],
    &[17, 18, 19, 20, 21],
    &[22],
];
const PARENT: usize = 1;
const GAIN_MM: f64 = 40.0;

pub struct Choice {
    pub eligible: bool,
    pub recipe: &'static str,
    pub position_mm: Vec<f64>,
    pub envelope_mm: Vec<f64>,
    pub shape_mm: Vec<f64>,
    pub flank_mm: Vec<f64>,
    pub direction_mm: Vec<f64>,
    pub legal: Vec<bool>,
}

fn pairs(n: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..n).flat_map(move |a| (a + 1..n).map(move |b| (a, b)))
}

fn shared(rows: &[Rows], gaps: &[Gap]) -> Rows {
    gaps[1..]
        .iter()
        .fold(rows[gaps[0].track].clone(), |out, g| {
            out.overlap(&rows[g.track])
        })
}

pub(super) fn eligible(p: &Packet, m: &Metadata<'_>, rows: &[Rows]) -> bool {
    let Some(first) = p.gaps.first() else {
        return false;
    };
    if p.gaps.len() < 3
        || (first.len() as f64 / p.fps) < 14.95
        || p.gaps
            .iter()
            .any(|g| (g.first, g.stop) != (first.first, first.stop))
        || pairs(p.gaps.len()).any(|(i, j)| p.gaps[i].track == p.gaps[j].track)
    {
        return false;
    }
    if m.declaration == Some(DECLARATION) && guard::bones(p, m).iter().flatten().count() == 39 {
        let names: Vec<_> = p
            .gaps
            .iter()
            .map(|g| {
                (p.kinds[g.track] == Kind::Set)
                    .then(|| m.set_names[g.track].as_deref())
                    .flatten()
            })
            .collect();
        if names.iter().all(Option::is_some) {
            let groups: [&[&str]; 4] = [
                &["LTHI", "LKNE", "LTIB", "LANK", "LHEE", "LTOE"],
                &["RTHI", "RKNE", "RTIB", "RANK", "RHEE", "RTOE"],
                &["LSHO", "LUPA", "LELB", "LFRM", "LWRA", "LWRB", "LFIN"],
                &["RSHO", "RUPA", "RELB", "RFRM", "RWRA", "RWRB", "RFIN"],
            ];
            if groups
                .into_iter()
                .chain([
                    &["LFHD", "RFHD", "LBHD", "RBHD"][..],
                    &["LASI", "RASI", "LPSI", "RPSI"][..],
                    &["LANK", "LHEE", "LTOE"][..],
                    &["RANK", "RHEE", "RTOE"][..],
                ])
                .any(|group| names.iter().all(|n| group.contains(&n.unwrap())))
            {
                return true;
            }
        }
    }
    let observations = shared(rows, &p.gaps);
    if observations.len() < 16 {
        return false;
    }
    let stride = (observations.len() / 128).max(1);
    let frames = observations.sampled(observations.len().div_ceil(stride), |i| i * stride);
    let mut edges = vec![Vec::new(); p.gaps.len()];
    for (a, b) in pairs(p.gaps.len()) {
        let mut distances: Vec<_> = frames
            .iter()
            .map(|&f| {
                let a = p.at(f, p.gaps[a].track).map(|x| x as f32);
                let b = p.at(f, p.gaps[b].track).map(|x| x as f32);
                let [x, y, z] = std::array::from_fn(|i| a[i] - b[i]);
                f64::from((x * x + y * y + z * z).sqrt())
            })
            .collect();
        let lo = quantile(&mut distances, 0.1);
        let hi = quantile(&mut distances, 0.9);
        if hi - lo <= 0.025 && hi <= 0.4 {
            edges[a].push(b);
            edges[b].push(a);
        }
    }
    let mut seen = vec![false; edges.len()];
    let mut todo = vec![0];
    while let Some(i) = todo.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        todo.extend(edges[i].iter().copied());
    }
    seen.into_iter().all(|yes| yes)
}

fn nan_quantile(values: impl Iterator<Item = f64>, q: f64) -> f64 {
    let mut values = values.filter(|x| x.is_finite()).collect::<Vec<_>>();
    quantile(&mut values, q)
}

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, count) = values
        .filter(|x| x.is_finite())
        .fold((0.0, 0), |(sum, n), x| (sum + x, n + 1));
    sum / count as f64
}

fn family_center(values: &[Point]) -> Point {
    let centers: Vec<_> = FAMILIES
        .iter()
        .map(|family| {
            std::array::from_fn(|axis| {
                nan_quantile(
                    family
                        .iter()
                        .filter_map(|&r| values.get(r).map(|p| p[axis])),
                    0.5,
                )
            })
        })
        .collect();
    if centers.iter().filter(|&&p| finite(p)).count() < 2 {
        return MISSING;
    }
    std::array::from_fn(|axis| nan_quantile(centers.iter().map(|p| p[axis]), 0.5))
}

fn length_center(values: &[f64]) -> f64 {
    nan_quantile(
        FAMILIES
            .iter()
            .map(|family| nan_quantile(family.iter().filter_map(|&r| values.get(r).copied()), 0.5)),
        0.5,
    )
}

struct Flank {
    start: usize,
    anchor: usize,
    expected: Vec<Point>,
}

fn flanks(p: &Packet, rows: &[Rows], g: Gap) -> (f64, Vec<Flank>) {
    let seen = &rows[g.track];
    let speed = nan_quantile(
        seen.runs()
            .iter()
            .flat_map(|r| r.start + 1..r.end)
            .map(|f| norm(sub(p.at(f, g.track), p.at(f - 1, g.track)))),
        0.9,
    );
    let width = g
        .len()
        .min((p.fps * 0.15).round_ties_even().max(1.0) as usize);
    let left = seen.before(g.first, 1).into_iter().next();
    let right = seen.after(g.stop, 1).into_iter().next();
    let mut flanks = Vec::new();
    for (start, anchor, prev) in [
        (g.first, left, left.and_then(|f| f.checked_sub(1))),
        (g.stop - width, right, right.map(|f| f + 1)),
    ] {
        let Some(anchor) = anchor else {
            continue;
        };
        let nearest = (start..start + width)
            .map(|f| f.abs_diff(anchor))
            .min()
            .unwrap();
        let target = p.at(anchor, g.track);
        let slope = prev
            .filter(|&f| nearest <= width && seen.contains(f))
            .map(|f| sub(target, p.at(f, g.track)));
        let expected = (start..start + width)
            .map(|f| {
                slope.map_or(target, |v| {
                    add(target, scale(v, f.abs_diff(anchor).min(width) as f64))
                })
            })
            .collect();
        flanks.push(Flank {
            start,
            anchor,
            expected,
        });
    }
    (if speed.is_finite() { speed } else { 0.0 }, flanks)
}

fn frame(p: &Packet, f: usize, triple: [usize; 3]) -> (Point, f64, [Point; 3]) {
    let [a, b, c] = triple.map(|t| p.at(f, t));
    let (u, v) = (sub(b, a), sub(c, a));
    let n = cross(u, v);
    let lengths = [norm(u), norm(v), norm(sub(u, v))];
    let height = norm(n) / lengths.into_iter().fold(0.001, f64::max);
    if height <= 0.03 || !height.is_finite() {
        return (lengths, f64::NAN, [MISSING; 3]);
    }
    let u = u.map(|x| x / lengths[0].max(1e-9));
    let z = n.map(|x| x / norm(n).max(1e-9));
    (lengths, height, [u, cross(z, u), z])
}

fn basis(
    p: &Packet,
    m: &Metadata<'_>,
    geoms: &[guard::Geometry],
    observed: &[usize],
    query: &[usize],
) -> Option<Vec<[Point; 3]>> {
    let mut support: Vec<_> = geoms.iter().flat_map(guard::Geometry::donors).collect();
    support.sort_by(|&a, &b| m.uids[a].cmp(&m.uids[b]));
    support.dedup();
    support.retain(|&i| {
        !p.gaps.iter().any(|g| g.track == i)
            && [observed, query].into_iter().all(|frames| {
                frames.iter().filter(|&&f| finite(p.at(f, i))).count() as f64
                    >= frames.len() as f64 * 0.8
            })
    });
    support.truncate(10);
    let mut best = f64::INFINITY;
    let mut result = None;
    for (a, b) in pairs(support.len()) {
        for c in b + 1..support.len() {
            let triple = [a, b, c].map(|i| support[i]);
            let values: Vec<_> = observed
                .iter()
                .chain(query)
                .map(|&f| frame(p, f, triple))
                .collect();
            let (before, during) = values.split_at(observed.len());
            if [before, during].into_iter().any(|block| {
                (block.iter().filter(|v| v.1.is_finite()).count() as f64) < block.len() as f64 * 0.8
            }) {
                continue;
            }
            let range = |axis| {
                let mut x: Vec<_> = before
                    .iter()
                    .filter(|e| e.1.is_finite())
                    .map(|e| e.0[axis])
                    .collect();
                quantile(&mut x, 0.9) - quantile(&mut x, 0.1)
            };
            let score =
                (range(0) + range(1) + range(2)) / nan_quantile(values.iter().map(|v| v.1), 0.5);
            if score < best {
                result = Some(values.into_iter().map(|(_, _, axes)| axes).collect());
                best = score;
            }
        }
    }
    result
}

pub(super) fn choose(
    p: &Packet,
    m: &Metadata<'_>,
    rows: &[Rows],
    bank: &[Vec<Point>],
    cache: Option<&guard::PairExtrema>,
) -> super::Choice {
    let mut out = Choice {
        eligible: eligible(p, m, rows),
        recipe: RECIPES[PARENT],
        position_mm: vec![],
        envelope_mm: vec![],
        shape_mm: vec![],
        flank_mm: vec![],
        direction_mm: vec![],
        legal: vec![],
    };
    if !out.eligible {
        return out;
    }
    let gap = p.gaps[0];
    let n = p.gaps.len();
    let width = gap.len();
    let mut probes = evenly(width, width.min(41));
    probes.dedup();
    let viewer =
        gap.first > 0 && gap.stop < p.frames && p.gaps.iter().all(|g| !m.names[g.track].is_empty());
    let recipes = bank.len() - usize::from(!viewer);
    let at = |r: usize, i: usize, offset: usize| bank[r][i * width + offset];
    let bones = guard::bones(p, m);
    let geoms: Vec<_> = p
        .gaps
        .iter()
        .map(|&g| guard::geometry(p, m, rows, g, &bones, cache))
        .collect();
    let donors: Vec<_> = (gap.first..gap.stop)
        .map(|f| rows.iter().any(|r| r.contains(f)))
        .collect();
    out.legal = bank[..recipes]
        .iter()
        .map(|recipe| {
            recipe
                .iter()
                .zip(&bank[PARENT])
                .enumerate()
                .all(|(row, (&new, &old))| {
                    if finite(old) {
                        finite(new)
                    } else {
                        !finite(new) || donors[row % width]
                    }
                })
        })
        .collect();

    let mut position = vec![Vec::new(); recipes];
    let mut envelope = vec![Vec::new(); recipes];
    let mut form = vec![Vec::new(); recipes];
    let mut lengths = vec![Vec::new(); recipes];
    let mut against_observed = vec![Vec::new(); recipes];
    let mut local_direction = vec![Vec::new(); recipes];
    let obs = shared(rows, &p.gaps);
    let obs = if obs.len() >= 16 {
        obs.linspace(128)
    } else {
        Vec::new()
    };
    let axes = if obs.is_empty() {
        None
    } else {
        let query: Vec<_> = probes.iter().map(|i| gap.first + i).collect();
        basis(p, m, &geoms, &obs, &query)
    };
    let known_vector =
        |f: usize, i: usize, j: usize| sub(p.at(f, p.gaps[j].track), p.at(f, p.gaps[i].track));
    let pair_ranges: Vec<_> = pairs(n)
        .map(|(i, j)| {
            let mut values: Vec<_> = obs.iter().map(|&f| norm(known_vector(f, i, j))).collect();
            let length = [quantile(&mut values, 0.02), quantile(&mut values, 0.98)];
            let local = axes.as_ref().map(|axes| {
                std::array::from_fn::<_, 3, _>(|axis| {
                    let mut d: Vec<_> = obs
                        .iter()
                        .zip(axes)
                        .map(|(&f, a)| dot(a[axis], known_vector(f, i, j)))
                        .filter(|x| x.is_finite())
                        .collect();
                    [quantile(&mut d, 0.05), quantile(&mut d, 0.95)]
                })
            });
            (length, local)
        })
        .collect();

    for (probe, &offset) in probes.iter().enumerate() {
        let frame = gap.first + offset;
        for (i, geom) in geoms.iter().enumerate() {
            let points: Vec<_> = (0..recipes).map(|r| at(r, i, offset)).collect();
            let center = family_center(&points);
            for (r, point) in points.into_iter().enumerate() {
                position[r].push(norm(sub(point, center)));
                if geom.donors().next().is_some() {
                    envelope[r].push(geom.violation(p, frame, point));
                }
            }
        }
        for ((i, j), (bound, ranges)) in pairs(n).zip(&pair_ranges) {
            let vectors: Vec<_> = (0..recipes)
                .map(|r| sub(at(r, j, offset), at(r, i, offset)))
                .collect();
            let center = family_center(&vectors);
            let shape_lengths: Vec<_> = vectors.iter().map(|&v| norm(v)).collect();
            let loc = length_center(&shape_lengths);
            for (r, (&v, &length)) in vectors.iter().zip(&shape_lengths).enumerate() {
                form[r].push(norm(sub(v, center)));
                lengths[r].push((length - loc).abs());
                against_observed[r].push(breach(length, *bound));
                if let (Some(ranges), Some(axes)) = (ranges, axes.as_ref()) {
                    let local = axes[obs.len() + probe];
                    local_direction[r].push(norm(std::array::from_fn(|a| {
                        breach(dot(v, local[a]), ranges[a])
                    })));
                }
            }
        }
    }
    let flank: Vec<_> = p.gaps.iter().map(|&g| flanks(p, rows, g)).collect();
    for r in 0..recipes {
        let q90 = |values: &mut Vec<f64>| {
            values.retain(|x| x.is_finite());
            1000.0 * quantile(values, 0.9)
        };
        out.position_mm.push(q90(&mut position[r]));
        out.envelope_mm.push(if envelope[r].is_empty() {
            0.0
        } else {
            q90(&mut envelope[r])
        });
        let shape = q90(&mut form[r]) + q90(&mut lengths[r]);
        out.shape_mm.push(
            shape
                + if obs.is_empty() {
                    0.0
                } else {
                    q90(&mut against_observed[r])
                },
        );
        let boundary = mean(flank.iter().enumerate().map(|(i, (pace, sides))| {
            mean(sides.iter().map(|s| {
                let penalties = s.expected.iter().enumerate().map(|(step, &expect)| {
                    let f = s.start + step;
                    let over = norm(sub(at(r, i, f - gap.first), expect))
                        - pace * f.abs_diff(s.anchor) as f64;
                    if over.is_finite() {
                        over.max(0.0)
                    } else {
                        f64::NAN
                    }
                });
                nan_quantile(penalties, 0.75)
            }))
        }));
        out.flank_mm.push(if boundary.is_finite() {
            1000.0 * boundary
        } else {
            0.0
        });
        let mut direction = if axes.is_some() {
            q90(&mut local_direction[r])
        } else {
            0.0
        };
        if !obs.is_empty() {
            for (anchor, offset) in [(gap.first.checked_sub(1), 0), (Some(gap.stop), width - 1)] {
                let Some(f) = anchor
                    .filter(|&f| f < p.frames && p.gaps.iter().all(|g| finite(p.at(f, g.track))))
                else {
                    continue;
                };
                direction += 1000.0
                    * mean(pairs(n).map(|(i, j)| {
                        let v = sub(at(r, j, offset), at(r, i, offset));
                        let a = p.at(f, p.gaps[i].track).map(|x| x as f32);
                        let b = p.at(f, p.gaps[j].track).map(|x| x as f32);
                        let reference = std::array::from_fn(|k| b[k] - a[k]);
                        let [x, y, z] = reference;
                        let length = f64::from((x * x + y * y + z * z).sqrt());
                        if !finite(v) {
                            return f64::NAN;
                        }
                        let align = dot(v, reference.map(f64::from)) / (norm(v) * length).max(1e-9);
                        (1.0 - align.clamp(-1.0, 1.0)) * length
                    }));
            }
        }
        out.direction_mm.push(direction);
    }
    let score = |r: usize| {
        let value = out.position_mm[r]
            + out.envelope_mm[r]
            + out.shape_mm[r]
            + out.flank_mm[r]
            + out.direction_mm[r];
        if out.legal[r] && value.is_finite() {
            value
        } else {
            f64::INFINITY
        }
    };
    let best = (0..recipes)
        .min_by(|&a, &b| score(a).total_cmp(&score(b)))
        .unwrap();
    let inc = score(PARENT);
    if bank[PARENT].iter().any(|&p| finite(p)) && inc.is_finite() && inc - score(best) > GAIN_MM {
        out.recipe = RECIPES[best];
    }
    out
}

fn evenly(width: usize, count: usize) -> Vec<usize> {
    if count == 1 {
        return vec![0];
    }
    let step = (width - 1) as f64 / (count - 1) as f64;
    (0..count)
        .map(|i| {
            if i == count - 1 {
                width - 1
            } else {
                (i as f64 * step) as usize
            }
        })
        .collect()
}

fn breach(x: f64, [lo, hi]: [f64; 2]) -> f64 {
    if x.is_finite() && lo.is_finite() && hi.is_finite() {
        0.0_f64.max(lo - x).max(x - hi)
    } else {
        f64::NAN
    }
}
