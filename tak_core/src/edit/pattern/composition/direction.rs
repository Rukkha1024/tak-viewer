//! N06 measured direction check and the independently applied prefix rule.
use super::{guard, quantile, Metadata};
use crate::edit::pattern::{
    finite,
    long::{numeric::triangle32, DECLARATION},
    math::*,
    rows::Rows,
    Gap, Kind, Packet, Point, MISSING,
};
use std::collections::BTreeMap;

const GROUPS: [&[&str]; 7] = [
    &["LASI", "RASI"],
    &["LPSI", "RPSI"],
    &["LFHD", "RFHD", "LBHD", "RBHD"],
    &["LANK", "LHEE", "LTOE"],
    &["RANK", "RHEE", "RTOE"],
    &["LWRA", "LWRB"],
    &["RWRA", "RWRB"],
];

pub struct Directional {
    pub xyz: Vec<Point>,
    pub reason: Vec<u8>,
    pub prefix: Vec<bool>,
}

fn pairs(n: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..n).flat_map(move |a| (a + 1..n).map(move |b| (a, b)))
}

fn unit(point: Point) -> Point {
    let length = norm(point);
    if length > 1e-8 {
        point.map(|x| x / length)
    } else {
        MISSING
    }
}

fn centered(mut points: Vec<Point>) -> Vec<Point> {
    let mid = mean(&points);
    for point in &mut points {
        *point = sub(*point, mid);
    }
    points
}

fn mean(points: &[Point]) -> Point {
    scale(
        points.iter().copied().fold([0.0; 3], add),
        1.0 / points.len() as f64,
    )
}

fn shape_match(a: &[Point], b: &[Point]) -> f64 {
    let mut best = 1.0_f64;
    for (i, j) in pairs(a.len()) {
        let cosine = dot(unit(sub(a[j], a[i])), unit(sub(b[j], b[i])));
        if !cosine.is_finite() {
            return f64::NAN;
        }
        best = best.min(cosine);
    }
    best
}

fn candidates(labels: &[&str]) -> Vec<[String; 3]> {
    if labels
        .iter()
        .any(|n| n.ends_with("ASI") || n.ends_with("PSI"))
    {
        let pivots = if labels[0].ends_with("ASI") {
            ["LPSI", "RPSI"]
        } else {
            ["LASI", "RASI"]
        };
        return ["C7", "T10", "STRN", "CLAV", "LTHI", "RTHI"]
            .map(|n| [pivots[0], pivots[1], n].map(str::to_owned))
            .to_vec();
    }
    if labels.iter().any(|n| n.ends_with("HD")) {
        let pool: Vec<_> = GROUPS[2]
            .iter()
            .copied()
            .filter(|n| !labels.contains(n))
            .chain(["C7", "LSHO", "RSHO", "CLAV", "T10"])
            .take(5)
            .collect();
        return pairs(pool.len())
            .flat_map(|(a, b)| {
                let pool = &pool;
                (b + 1..pool.len()).map(move |c| [pool[a], pool[b], pool[c]].map(str::to_owned))
            })
            .collect();
    }
    let side = &labels[0][..1];
    let other = if side == "L" { "R" } else { "L" };
    let named = |x| format!("{side}{x}");
    if labels[0].ends_with("WRA") || labels[0].ends_with("WRB") {
        let mut wrist = ["FIN", "UPA", "SHO"]
            .map(|n| [named("ELB"), named("FRM"), named(n)])
            .to_vec();
        wrist.push([named("ELB"), named("FIN"), named("SHO")]);
        wrist.push(["LSHO", "RSHO", "T10"].map(str::to_owned));
        return wrist;
    }
    let mut foot = ["THI", "ASI", "TOE", "HEE"]
        .map(|n| [named("KNE"), named("TIB"), named(n)])
        .to_vec();
    foot.push([named("KNE"), named("TIB"), format!("{other}KNE")]);
    foot.push([named("ASI"), format!("{other}ASI"), named("KNE")]);
    foot.push(["LASI", "RASI", "T10"].map(str::to_owned));
    foot
}

fn triangles(p: &Packet, f: usize, [a, b, c]: [usize; 3]) -> [[f64; 3]; 3] {
    triangle32(p.at(f, a), p.at(f, b), p.at(f, c))
}

fn reference(
    p: &Packet,
    rows: &[Rows],
    cols: &BTreeMap<&str, usize>,
    labels: &[&str],
    ids: &[usize],
    a: usize,
    b: usize,
) -> Option<Vec<Vec<Point>>> {
    let visible = ids[1..]
        .iter()
        .fold(rows[ids[0]].clone(), |r, &i| r.overlap(&rows[i]));
    if visible.len() < 16 {
        return None;
    }
    let sampled = visible.linspace(128);
    let poses = |f| centered(ids.iter().map(|&t| p.at(f, t)).collect());
    let known: Vec<_> = sampled.iter().map(|&f| poses(f)).collect();
    let mut contenders = Vec::new();
    let quality = |test: &[Vec<Point>]| {
        let mut angles: Vec<_> = known
            .iter()
            .zip(test)
            .map(|(a, b)| shape_match(a, b))
            .filter(|x| x.is_finite())
            .collect();
        if angles.len() * 4 >= known.len() * 3 {
            quantile(&mut angles, 0.1)
        } else {
            f64::NAN
        }
    };
    for names in candidates(labels) {
        let [Some(i), Some(j), Some(k)] = names.each_ref().map(|n| cols.get(n.as_str()).copied())
        else {
            continue;
        };
        let tri = [i, j, k];
        if tri.iter().any(|t| ids.contains(t)) {
            continue;
        }
        let bases: Vec<_> = sampled.iter().map(|&f| triangles(p, f, tri)).collect();
        let local: Vec<_> = known
            .iter()
            .zip(&bases)
            .map(|(pose, &basis)| {
                pose.iter()
                    .map(|&point| matvec(transpose(basis), point))
                    .collect::<Vec<_>>()
            })
            .collect();
        let parity = |k| k * 4 / sampled.len() % 2;
        let keep = |pose: &&Vec<Point>| pose.iter().all(|&point| finite(point));
        let blocks = [0, 1].map(|half| {
            local
                .iter()
                .enumerate()
                .filter(|(k, p)| parity(*k) == half && keep(p))
                .map(|(_, p)| p)
                .collect::<Vec<_>>()
        });
        if blocks.iter().any(|block| block.len() < 6) {
            continue;
        }
        let medians = |values: &[&Vec<Point>]| {
            (0..ids.len())
                .map(|i| {
                    std::array::from_fn(|axis| {
                        quantile(
                            &mut values.iter().map(|v| v[i][axis]).collect::<Vec<_>>(),
                            0.5,
                        )
                    })
                })
                .collect::<Vec<_>>()
        };
        let held = blocks.each_ref().map(|x| medians(x));
        let predicted = |pose: &[Point], f| {
            pose.iter()
                .map(|&point| matvec(triangles(p, f, tri), point))
                .collect::<Vec<_>>()
        };
        let replay: Vec<_> = sampled
            .iter()
            .enumerate()
            .map(|(k, &f)| predicted(&held[1 - parity(k)], f))
            .collect();
        let score = quality(&replay);
        if !(score > 0.5) {
            continue;
        }
        let model = medians(&local.iter().filter(keep).collect::<Vec<_>>());
        let anchors = [a.checked_sub(1), Some(b)].map(|end| {
            let f = end.filter(|&f| visible.contains(f))?;
            let rotation = transpose(triangles(p, f, tri));
            let carried: Vec<_> = poses(f)
                .into_iter()
                .map(|point| matvec(rotation, point))
                .collect();
            carried
                .iter()
                .all(|&point| finite(point))
                .then_some(carried)
        });
        let reach = (0.25 * p.fps).round_ties_even().max(1.0);
        let mut query = Vec::new();
        for f in a..b {
            let basis = triangles(p, f, tri);
            let mut cloud = predicted(&model, f);
            for (anchor, steps) in anchors.iter().zip([f - a, b - 1 - f]) {
                if let Some(anchor) = anchor {
                    let weight = (1.0 - steps as f64 / reach).clamp(0.0, 1.0);
                    for ((point, &reference), &center) in cloud.iter_mut().zip(anchor).zip(&model) {
                        *point = add(*point, scale(matvec(basis, sub(reference, center)), weight));
                    }
                }
            }
            query.push(cloud);
        }
        contenders.push((score, query));
    }
    let mirrors: Option<Vec<_>> = labels
        .iter()
        .map(|n| {
            let side = if n.starts_with('L') { 'R' } else { 'L' };
            cols.get(format!("{side}{}", &n[1..]).as_str())
                .copied()
                .filter(|t| !ids.contains(t))
        })
        .collect();
    if let Some(mirrors) = mirrors {
        for (l, r) in [("LASI", "RASI"), ("LPSI", "RPSI"), ("LSHO", "RSHO")] {
            let reflect = |f| {
                let cloud = centered(mirrors.iter().map(|&t| p.at(f, t)).collect());
                let a = p.at(f, cols[l]).map(|x| x as f32);
                let b = p.at(f, cols[r]).map(|x| x as f32);
                let [x, y, z] = std::array::from_fn(|i| a[i] - b[i]);
                let n = (x * x + y * y + z * z).sqrt();
                let axis = if n > 1e-8 {
                    [x / n, y / n, z / n].map(f64::from)
                } else {
                    MISSING
                };
                cloud
                    .into_iter()
                    .map(|point| sub(point, scale(axis, 2.0 * dot(point, axis))))
                    .collect::<Vec<_>>()
            };
            let score = quality(&sampled.iter().map(|&f| reflect(f)).collect::<Vec<_>>());
            if score > 0.5 {
                contenders.push((score, (a..b).map(reflect).collect()));
            }
        }
    }
    contenders.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut chosen = vec![vec![MISSING; ids.len()]; b - a];
    for (_, points) in contenders {
        for (current, replacement) in chosen.iter_mut().zip(points) {
            if !finite(current[0]) && replacement.iter().all(|&x| finite(x)) {
                *current = replacement;
            }
        }
    }
    Some(chosen)
}

fn toe_check(
    p: &Packet,
    rows: &[Rows],
    ids: &[usize],
    labels: &[&str],
    cols: &BTreeMap<&str, usize>,
) -> Option<(usize, [[f64; 2]; 3])> {
    if ids.len() != 2
        || labels[0][..1] != labels[1][..1]
        || !labels.iter().any(|n| n.ends_with("ANK"))
        || !labels.iter().any(|n| n.ends_with("HEE"))
    {
        return None;
    }
    let toe = cols[format!("{}TOE", &labels[0][..1]).as_str()];
    let share = rows[ids[0]].overlap(&rows[ids[1]]).overlap(&rows[toe]);
    if share.len() < 16 {
        return None;
    }
    let mut observed = [Vec::new(), Vec::new(), Vec::new()];
    for f in share.runs().iter().flat_map(|r| r.clone()) {
        let [a, b, toe] = [ids[0], ids[1], toe].map(|i| p.at(f, i).map(|x| x as f32));
        for (values, (l, r)) in observed.iter_mut().zip([(a, toe), (b, toe), (b, a)]) {
            let [x, y, z] = std::array::from_fn(|i| l[i] - r[i]);
            values.push(f64::from((x * x + y * y + z * z).sqrt()));
        }
    }
    Some((
        toe,
        observed
            .each_mut()
            .map(|x| [quantile(x, 0.05), quantile(x, 0.95)]),
    ))
}

pub(super) fn check(
    p: &Packet,
    m: &Metadata<'_>,
    rows: &[Rows],
    base: &[Point],
    proposals: &[Point],
    enabled: &[bool],
) -> Directional {
    let mut out = Directional {
        xyz: proposals.to_vec(),
        reason: vec![0; base.len()],
        prefix: vec![false; base.len()],
    };
    if !enabled.iter().any(|&x| x)
        || m.declaration != Some(DECLARATION)
        || guard::bones(p, m).iter().flatten().count() != 39
    {
        return out;
    }
    let cols: BTreeMap<_, _> = m
        .set_names
        .iter()
        .zip(&p.kinds)
        .enumerate()
        .filter_map(|(t, (n, kind))| (*kind == Kind::Set).then(|| (n.as_deref().unwrap(), t)))
        .collect();
    let mut offset = 0;
    let layout: Vec<_> = p
        .gaps
        .iter()
        .filter_map(|&gap| {
            let at = offset;
            offset += gap.len();
            if !enabled[at] || p.kinds[gap.track] != Kind::Set {
                return None;
            }
            if gap.first == 0
                && 1000.0 * gap.len() as f64 / p.fps <= 15000.0
                && gap.stop < p.frames
                && rows[gap.track].contains(gap.stop)
            {
                for i in at..offset {
                    out.prefix[i] = finite(base[i]);
                }
            }
            Some((gap, at))
        })
        .collect();
    for group in GROUPS {
        let gaps: Vec<_> = group
            .iter()
            .flat_map(|&n| {
                let track = cols[n];
                layout
                    .iter()
                    .copied()
                    .filter(move |&(g, _)| track == g.track)
            })
            .collect();
        let mut edges: Vec<_> = gaps.iter().flat_map(|(g, _)| [g.first, g.stop]).collect();
        edges.sort_unstable();
        edges.dedup();
        for edge in edges.windows(2) {
            let [a, b] = [edge[0], edge[1]];
            let active: Vec<(Gap, usize)> = gaps
                .iter()
                .copied()
                .filter(|(g, _)| g.first <= a && b <= g.stop)
                .collect();
            if active.len() < 2 {
                continue;
            }
            let positions = |f| active.iter().map(move |(g, offset)| offset + f - g.first);
            if (a..b)
                .flat_map(positions)
                .all(|i| base[i] == proposals[i] || !finite(base[i]) && !finite(proposals[i]))
            {
                continue;
            }
            let ids: Vec<_> = active.iter().map(|(g, _)| g.track).collect();
            let labels: Vec<_> = ids
                .iter()
                .map(|&t| m.set_names[t].as_deref().unwrap())
                .collect();
            let Some(expected) = reference(p, rows, &cols, &labels, &ids, a, b) else {
                continue;
            };
            let toe = if active
                .iter()
                .all(|(g, _)| 1000.0 * g.len() as f64 / p.fps > 15000.0)
            {
                toe_check(p, rows, &ids, &labels, &cols)
            } else {
                None
            };
            for (frame, known) in (a..b).zip(expected) {
                let new: Vec<_> = positions(frame).map(|i| proposals[i]).collect();
                if !(shape_match(&new, &known) < 0.5) || new.iter().any(|&point| !finite(point)) {
                    continue;
                }
                let old: Vec<_> = positions(frame).map(|i| base[i]).collect();
                let (direction, why) = if shape_match(&old, &known) >= 0.5 {
                    (old, 1)
                } else {
                    let center = mean(&new);
                    let reference = mean(&known);
                    (
                        known
                            .into_iter()
                            .map(|v| add(center, sub(v, reference)).map(|x| x as f32 as f64))
                            .collect(),
                        2,
                    )
                };
                if let Some((toe, limits)) = toe.filter(|(t, _)| rows[*t].contains(frame)) {
                    let tip = p.at(frame, toe);
                    let norm32 = |a: Point, b: Point| {
                        let [x, y, z] = std::array::from_fn(|i| a[i] as f32 - b[i] as f32);
                        f64::from((x * x + y * y + z * z).sqrt())
                    };
                    let residual = |pair: &[Point]| {
                        [
                            norm32(pair[0], tip),
                            norm32(pair[1], tip),
                            norm32(pair[1], pair[0]),
                        ]
                        .into_iter()
                        .zip(limits)
                        .map(|(x, [lo, hi])| (lo - x).max(x - hi))
                        .fold(0.0, f64::max)
                    };
                    if residual(&new) <= residual(&direction) {
                        continue;
                    }
                }
                for (i, point) in positions(frame).zip(direction) {
                    out.xyz[i] = point;
                    out.reason[i] = why;
                }
            }
        }
    }
    for (i, &prefix) in out.prefix.iter().enumerate() {
        if prefix {
            out.xyz[i] = base[i];
        }
    }
    out
}
