//! N12 one-sided reconstruction and named opposite-side fallback.
use super::{guard, quantile, Metadata};
use crate::edit::pattern::{finite, math::*, rows::Rows, Gap, Kind, Mat3, Packet, Point, MISSING};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
enum Method {
    Wrapped,
    Bilateral,
    Ridge,
    Joined,
}
use Method::*;

const WIDTHS: [f64; 9] = [0.1, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 20.0, 30.0];
const START: [[Method; 9]; 5] = [
    [
        Wrapped, Wrapped, Wrapped, Wrapped, Ridge, Ridge, Ridge, Wrapped, Wrapped,
    ],
    [
        Ridge, Ridge, Ridge, Ridge, Ridge, Ridge, Ridge, Joined, Joined,
    ],
    [
        Wrapped, Wrapped, Wrapped, Wrapped, Bilateral, Bilateral, Bilateral, Wrapped, Wrapped,
    ],
    [
        Wrapped, Wrapped, Wrapped, Wrapped, Ridge, Ridge, Ridge, Wrapped, Wrapped,
    ],
    [
        Ridge, Ridge, Ridge, Ridge, Joined, Joined, Joined, Ridge, Ridge,
    ],
];
const END: [[Method; 9]; 5] = [
    [
        Joined, Joined, Joined, Joined, Joined, Joined, Joined, Ridge, Ridge,
    ],
    [
        Ridge, Ridge, Ridge, Ridge, Wrapped, Wrapped, Wrapped, Ridge, Ridge,
    ],
    [
        Joined, Joined, Joined, Joined, Ridge, Joined, Ridge, Wrapped, Wrapped,
    ],
    [
        Wrapped, Wrapped, Wrapped, Wrapped, Joined, Joined, Joined, Wrapped, Wrapped,
    ],
    [
        Ridge, Ridge, Ridge, Ridge, Ridge, Ridge, Ridge, Wrapped, Wrapped,
    ],
];

pub struct EdgePrediction {
    pub xyz: Vec<Point>,
    pub risk_mm: Vec<f64>,
    pub rigid: Vec<Point>,
    pub ridge: Vec<Point>,
    pub lookup: Vec<Point>,
    pub joined: Vec<Point>,
    pub opposite: Vec<Point>,
}

fn route(p: &Packet, g: Gap) -> Method {
    let seconds = g.len() as f64 / p.fps;
    if seconds > 30.0 || (g.first == 0 && g.stop == p.frames) {
        return Wrapped;
    }
    let peak = (g.first..g.stop)
        .map(|f| {
            p.kinds
                .iter()
                .enumerate()
                .filter(|&(t, &kind)| {
                    (kind != Kind::Unlabeled || t == g.track) && !finite(p.at(f, t))
                })
                .count()
        })
        .max()
        .unwrap();
    let tier = [1, 2, 5, 10].partition_point(|&x| x < peak);
    let width = (0..WIDTHS.len())
        .min_by(|&a, &b| {
            (WIDTHS[a] - seconds)
                .abs()
                .total_cmp(&(WIDTHS[b] - seconds).abs())
        })
        .unwrap();
    if g.first == 0 {
        START[tier][width]
    } else {
        END[tier][width]
    }
}

fn grid(p: &Packet, f: usize, donors: &[usize]) -> (Point, Vec<Point>) {
    let points = donors.iter().map(|&t| p.at(f, t)).collect::<Vec<_>>();
    let center = scale(
        points.iter().copied().fold([0.0; 3], add),
        1.0 / donors.len() as f64,
    );
    (
        center,
        points.into_iter().map(|point| sub(point, center)).collect(),
    )
}

fn local(
    p: &Packet,
    frame: usize,
    donors: &[usize],
    reference: &[Point],
) -> (Vec<f64>, Point, Mat3) {
    let (center, points) = grid(p, frame, donors);
    let mut rotation = eye();
    if donors.len() >= 3 {
        let cov = std::array::from_fn(|i| {
            std::array::from_fn(|j| points.iter().zip(reference).map(|(a, b)| a[i] * b[j]).sum())
        });
        let (mut u, s, vt) = svd3(cov);
        if s[1] > 1e-8 {
            if det(matmul(u, vt)) < 0.0 {
                for row in &mut u {
                    row[2] = -row[2];
                }
            }
            rotation = matmul(u, vt);
        }
    }
    let features = points
        .into_iter()
        .flat_map(|point| matvec(transpose(rotation), point))
        .collect();
    (features, center, rotation)
}

struct Fits<'a> {
    x: Vec<&'a [f64]>,
    y: Vec<Point>,
    xm: Vec<f64>,
    ym: Point,
    coefs: Vec<Point>,
}

impl<'a> Fits<'a> {
    fn new(x: Vec<&'a [f64]>, y: Vec<Point>) -> Option<Self> {
        let n = x.len() as f64;
        let xm: Vec<_> = (0..x[0].len())
            .map(|k| x.iter().map(|r| r[k]).sum::<f64>() / n)
            .collect();
        let ym = scale(y.iter().copied().fold([0.0; 3], add), n.recip());
        let delta: Vec<Vec<_>> = x
            .iter()
            .map(|row| row.iter().zip(&xm).map(|(a, b)| a - b).collect())
            .collect();
        let dev: Vec<_> = y.iter().map(|&p| sub(p, ym)).collect();
        let penalty = (delta.iter().flatten().map(|v| v * v).sum::<f64>() * 0.001
            / xm.len() as f64)
            .max(1e-6);
        let coefs = ridge(&delta, &dev, penalty)?;
        Some(Self {
            x,
            y,
            xm,
            ym,
            coefs,
        })
    }

    fn query(&self, z: &[f64]) -> (Point, Point, f64) {
        let fit = z
            .iter()
            .zip(&self.xm)
            .zip(&self.coefs)
            .fold([0.0; 3], |sum, ((a, b), &c)| add(sum, scale(c, a - b)));
        let mut nearest = [(f64::INFINITY, usize::MAX); 5];
        for (i, x) in self.x.iter().enumerate() {
            let distance = x.iter().zip(z).map(|(a, b)| (a - b).powi(2)).sum::<f64>();
            let at = nearest.partition_point(|&(d, _)| d <= distance);
            let count = nearest.len();
            if at < count {
                nearest.copy_within(at..count - 1, at + 1);
                nearest[at] = (distance, i);
            }
        }
        let (weight, point) =
            nearest
                .iter()
                .take(self.x.len())
                .fold((0.0, [0.0; 3]), |(sum, p), &(d, i)| {
                    let w = 1.0 / (d + 0.003_f64.powi(2));
                    (sum + w, add(p, scale(self.y[i], w)))
                });
        (
            add(self.ym, fit),
            point.map(|x| x / weight),
            (nearest[0].0 / (z.len() as f64 / 3.0)).sqrt(),
        )
    }
}

fn dominant_donors(
    p: &Packet,
    m: &Metadata<'_>,
    seen: &[Rows],
    g: Gap,
    obs: &[usize],
) -> Vec<usize> {
    let mut donors = Vec::new();
    for (track, row) in seen.iter().enumerate() {
        if track == g.track {
            continue;
        }
        let coverage = row
            .runs()
            .iter()
            .map(|r| r.end.min(g.stop).saturating_sub(r.start.max(g.first)))
            .sum::<usize>();
        if coverage == 0 {
            continue;
        }
        let mut distances: Vec<_> = obs
            .iter()
            .filter(|&&f| row.contains(f))
            .map(|&f| norm(sub(p.at(f, g.track), p.at(f, track))))
            .collect();
        if distances.is_empty() {
            continue;
        }
        let lo = quantile(&mut distances, 0.1);
        let mid = quantile(&mut distances, 0.5);
        let hi = quantile(&mut distances, 0.9);
        let merit = hi - lo
            + 0.07 * mid
            + 0.025 * (1.0 - coverage as f64 / g.len() as f64)
            + 0.04 * (1.0 - distances.len() as f64 / obs.len() as f64);
        donors.push((merit, track));
    }
    donors.sort_by(|&(a, i), &(b, j)| a.total_cmp(&b).then(m.uids[i].cmp(&m.uids[j])));
    donors.into_iter().map(|(_, track)| track).collect()
}

fn decimal_point(point: Point) -> Point {
    point.map(|v| v as f32 as f64)
}

fn models(
    p: &Packet,
    m: &Metadata<'_>,
    seen: &[Rows],
    g: Gap,
    offset: usize,
    out: &mut EdgePrediction,
) {
    let obs = seen[g.track].linspace(320);
    if obs.is_empty() {
        return;
    }
    let donors = dominant_donors(p, m, seen, g, &obs);
    let mut groups = BTreeMap::<Vec<usize>, Vec<usize>>::new();
    for f in g.first..g.stop {
        let ds = donors
            .iter()
            .filter(|&&t| seen[t].contains(f))
            .take(8)
            .copied()
            .collect::<Vec<_>>();
        if !ds.is_empty() {
            groups.entry(ds).or_default().push(f);
        }
    }
    let edge = if g.first == 0 { g.stop } else { g.first - 1 };
    for (mut ds, query) in groups {
        let training = loop {
            let frames: Vec<_> = obs
                .iter()
                .copied()
                .filter(|&f| ds.iter().all(|&t| seen[t].contains(f)))
                .collect();
            if frames.len() >= obs.len().min(16) || (ds.len() == 1 && !frames.is_empty()) {
                break frames;
            }
            ds.pop();
            if ds.is_empty() {
                break Vec::new();
            }
        };
        if training.is_empty() {
            continue;
        }
        let (_, reference) = grid(p, training[training.len() / 2], &ds);
        let (mut x, mut y) = (Vec::new(), Vec::new());
        for &f in &training {
            let (features, center, rotation) = local(p, f, &ds, &reference);
            x.push(features);
            y.push(matvec(transpose(rotation), sub(p.at(f, g.track), center)));
        }
        let Some(fits) = Fits::new(x.iter().map(Vec::as_slice).collect(), y.clone()) else {
            continue;
        };
        let mix = |r, k| add(scale(r, 0.75), scale(k, 0.25));
        let offset_median =
            std::array::from_fn(|i| quantile(&mut y.iter().map(|v| v[i]).collect::<Vec<_>>(), 0.5));
        let join = edge < p.frames
            && seen[g.track].contains(edge)
            && ds.iter().all(|&t| seen[t].contains(edge));
        let bias = if join {
            let (z, center, rotation) = local(p, edge, &ds, &reference);
            let (r, k, _) = fits.query(&z);
            sub(
                p.at(edge, g.track),
                add(center, matvec(rotation, mix(r, k))),
            )
        } else {
            [0.0; 3]
        };
        let mut errors = Vec::new();
        if training.len() >= 16 {
            for half in 0..2 {
                let is_train = |i| i * 4 / training.len() % 2 == half;
                let xi = x
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| is_train(i))
                    .map(|(_, row)| row.as_slice())
                    .collect();
                let yi = y
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| is_train(i))
                    .map(|(_, &point)| point)
                    .collect();
                if let Some(model) = Fits::new(xi, yi) {
                    for (i, row) in x.iter().enumerate().filter(|&(i, _)| !is_train(i)) {
                        let (r, k, _) = model.query(row);
                        errors.push(norm(sub(mix(r, k), y[i])));
                    }
                }
            }
        }
        let residual = quantile(&mut errors, 0.9);
        for f in query {
            let index = offset + f - g.first;
            let (z, center, rotation) = local(p, f, &ds, &reference);
            let (r, k, distance) = fits.query(&z);
            let world = |point| add(center, matvec(rotation, point));
            let taper = if join {
                (-(f.abs_diff(edge) as f64 / (0.20 * p.fps).max(1.0)).powi(2)).exp()
            } else {
                0.0
            };
            out.rigid[index] = decimal_point(world(offset_median));
            out.ridge[index] = decimal_point(world(r));
            out.lookup[index] = decimal_point(world(k));
            out.joined[index] = decimal_point(add(world(mix(r, k)), scale(bias, taper)));
            if residual.is_finite() {
                out.risk_mm[index] = 1000.0 * (residual + distance);
            }
        }
    }
}

fn opposite_near(name: &str) -> &[&str] {
    match name {
        "FRM" => &["ELB", "WRA", "WRB", "FIN", "UPA"],
        "ELB" => &["UPA", "SHO", "FRM", "WRA", "WRB"],
        "WRA" => &["WRB", "FRM", "ELB", "FIN"],
        "WRB" => &["WRA", "FRM", "ELB", "FIN"],
        "FIN" => &["WRA", "WRB", "FRM", "ELB"],
        "UPA" => &["SHO", "ELB", "FRM", "WRA"],
        "THI" => &["KNE", "ASI", "PSI", "TIB"],
        "TIB" => &["KNE", "ANK", "HEE", "THI"],
        "KNE" => &["THI", "TIB", "ANK", "ASI"],
        "HEE" => &["TOE", "ANK", "TIB", "KNE"],
        "TOE" => &["HEE", "ANK", "TIB", "KNE"],
        "ANK" => &["HEE", "TOE", "TIB", "KNE"],
        "FHD" => &["BHD", "SHO", "ASI"],
        "BHD" => &["FHD", "SHO", "PSI"],
        "ASI" => &["PSI", "THI", "SHO", "KNE"],
        "PSI" => &["ASI", "THI", "SHO", "KNE"],
        "SHO" => &["UPA", "ELB", "FHD", "BHD", "ASI"],
        _ => &[],
    }
}

fn orientation(p: &Packet, frame: usize, donors: [usize; 3]) -> Option<(Point, Mat3)> {
    let [o, a, b] = donors.map(|t| p.at(frame, t));
    let u = sub(a, o);
    let width = norm(u);
    let u = u.map(|x| x / width.max(1e-12));
    let v = cross(u, sub(b, o));
    let height = norm(v);
    let v = v.map(|x| x / height.max(1e-12));
    (width > 0.008 && height > 0.008).then_some((o, [u, cross(v, u), v]))
}

fn transfer(p: &Packet, m: &Metadata<'_>, seen: &[Rows], g: Gap, out: &mut [Point]) {
    if m.declaration != Some(crate::edit::pattern::long::DECLARATION)
        || p.kinds[g.track] != Kind::Set
        || guard::bones(p, m).iter().flatten().count() != 39
    {
        return;
    }
    let Some(name) = m.set_names[g.track].as_deref() else {
        return;
    };
    let Some((side, suffix)) = name.split_at_checked(1) else {
        return;
    };
    let other = match side {
        "L" => "R",
        "R" => "L",
        _ => return,
    };
    let lookup = |s, tag| {
        let name = format!("{s}{tag}");
        p.kinds
            .iter()
            .zip(m.set_names)
            .position(|(kind, value)| *kind == Kind::Set && value.as_deref() == Some(&name))
    };
    let Some(opposite) = lookup(other, suffix) else {
        return;
    };
    if seen[opposite].is_empty() {
        return;
    }
    let donors: Vec<_> = opposite_near(suffix)
        .iter()
        .filter_map(|&tag| Some((lookup(side, tag)?, lookup(other, tag)?)))
        .collect();
    let mut candidates = Vec::new();
    let mut priority = 0;
    for a in 0..donors.len() {
        for b in a + 1..donors.len() {
            for c in b + 1..donors.len() {
                let rank = priority;
                priority += 1;
                let contra = [a, b, c].map(|i| donors[i].1);
                let ipsi = [a, b, c].map(|i| donors[i].0);
                let obs = contra.iter().fold(seen[opposite].clone(), |rows, &track| {
                    rows.overlap(&seen[track])
                });
                if obs.len() < 8 {
                    continue;
                }
                let points: Vec<_> = obs
                    .linspace(256)
                    .into_iter()
                    .filter_map(|f| {
                        let (origin, axes) = orientation(p, f, contra)?;
                        Some(matvec(axes, sub(p.at(f, opposite), origin)))
                    })
                    .collect();
                if points.len() < 8 {
                    continue;
                }
                let mut at = std::array::from_fn(|i| {
                    quantile(&mut points.iter().map(|v| v[i]).collect::<Vec<_>>(), 0.5)
                });
                let spread = quantile(
                    &mut points.iter().map(|&v| norm(sub(v, at))).collect::<Vec<_>>(),
                    0.9,
                );
                at[2] *= -1.0;
                candidates.push((spread + 0.001 * rank as f64, rank, ipsi, at));
            }
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let axes: Vec<_> = ["ASI", "PSI", "SHO", "FHD", "BHD"]
        .into_iter()
        .filter_map(|tag| Some((lookup("L", tag)?, lookup("R", tag)?)))
        .collect();
    for (f, point) in (g.first..g.stop).zip(out) {
        *point = candidates
            .iter()
            .find_map(|&(_, _, ipsi, offset)| {
                let (o, basis) = orientation(p, f, ipsi)?;
                let placed = add(o, matvec(transpose(basis), offset));
                finite(placed).then_some(decimal_point(placed))
            })
            .or_else(|| {
                axes.iter().find_map(|&(left, right)| {
                    let v = sub(p.at(f, left), p.at(f, right));
                    let length = norm(v);
                    if !(length > 0.008) {
                        return None;
                    }
                    let v = v.map(|x| x / length);
                    donors.iter().find_map(|&(own, other)| {
                        let d = sub(p.at(f, opposite), p.at(f, other));
                        let placed = sub(add(p.at(f, own), d), scale(scale(v, 2.0), dot(v, d)));
                        finite(placed).then_some(decimal_point(placed))
                    })
                })
            })
            .unwrap_or(MISSING);
    }
}

pub(super) fn fill(
    p: &Packet,
    m: &Metadata<'_>,
    rows: &[Rows],
    guarded: &[Point],
    bilateral: &[Point],
) -> EdgePrediction {
    let empty = || vec![MISSING; guarded.len()];
    let mut out = EdgePrediction {
        xyz: guarded.to_vec(),
        risk_mm: vec![f64::NAN; guarded.len()],
        rigid: empty(),
        ridge: empty(),
        lookup: empty(),
        joined: empty(),
        opposite: empty(),
    };
    let mut at = 0;
    for &g in &p.gaps {
        let start = at;
        at += g.len();
        if g.first > 0 && g.stop < p.frames {
            continue;
        }
        out.risk_mm[start..at].fill(f64::INFINITY);
        models(p, m, rows, g, start, &mut out);
        let selected = match route(p, g) {
            Wrapped => guarded,
            Bilateral => bilateral,
            Ridge => &out.ridge,
            Joined => &out.joined,
        };
        for i in start..at {
            if finite(selected[i]) {
                out.xyz[i] = selected[i];
            }
            if !finite(out.xyz[i]) {
                out.xyz[i] = out.joined[i];
            }
        }
        if rows[g.track].is_empty() && out.xyz[start..at].iter().any(|&p| !finite(p)) {
            transfer(p, m, rows, g, &mut out.opposite[start..at]);
        }
        for i in start..at {
            if !finite(out.xyz[i]) {
                out.xyz[i] = out.opposite[i];
            }
            if !rows.iter().any(|r| r.contains(g.first + i - start)) {
                out.xyz[i] = MISSING;
            }
            let spread = 1000.0 * norm(sub(out.xyz[i], out.joined[i]));
            if out.risk_mm[i].is_finite() && spread.is_finite() {
                out.risk_mm[i] += spread;
            }
        }
    }
    out
}
