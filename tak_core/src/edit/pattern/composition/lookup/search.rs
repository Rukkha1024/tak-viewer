//! N07 exact neighborhood search and supported interpolation.
use crate::edit::pattern::{
    finite,
    math::{add, chol_apply, chol_factor, scale, sub},
    Point, MISSING,
};

fn features(base: &[Vec<f64>], frame: usize, phase: bool, fps: f64, rate: f64) -> Vec<f64> {
    if !phase {
        return base[frame].clone();
    }
    let [past, near_past, near_future, future] = [-0.20, -0.10, 0.10, 0.20].map(|step| {
        let offset = (step * fps * rate).round_ties_even() as isize;
        &base[frame.saturating_add_signed(offset).min(base.len() - 1)]
    });
    let mut out = base[frame].clone();
    out.extend(
        near_future
            .iter()
            .zip(near_past)
            .map(|(a, b)| 0.65 * (a - b)),
    );
    out.extend(
        future
            .iter()
            .zip(&base[frame])
            .zip(past)
            .map(|((a, b), c)| 0.32 * (a - 2.0 * b + c)),
    );
    out
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

struct Neighbor {
    frame: usize,
    features: Vec<f64>,
}

fn closest(
    bank: &[Neighbor],
    query: &[f64],
    window: f64,
    distances: &mut Vec<(f64, usize)>,
) -> ([usize; 10], [f64; 10]) {
    distances.clear();
    distances.extend(bank.iter().enumerate().map(|(i, point)| {
        (
            query
                .iter()
                .zip(&point.features)
                .map(|(a, b)| (a - b).powi(2))
                .sum(),
            i,
        )
    }));
    let compare = |&(a, i): &(f64, usize), &(b, j): &(f64, usize)| {
        a.total_cmp(&b)
            .then(bank[i].frame.cmp(&bank[j].frame))
            .then(i.cmp(&j))
    };
    let count = distances.len().min(72);
    distances.select_nth_unstable_by(count - 1, compare);
    let shortlist = &mut distances[..count];
    shortlist.sort_by(compare);
    let mut ids = [0; 10];
    let mut errors = [f64::INFINITY; 10];
    for (index, error) in ids.iter_mut().zip(&mut errors) {
        let &(d, j) = shortlist
            .iter()
            .find(|&&(d, _)| d.is_finite())
            .unwrap_or(&shortlist[0]);
        *index = j;
        if !d.is_finite() {
            continue;
        }
        *error = d;
        let frame = bank[j].frame;
        for (distance, track) in shortlist.iter_mut() {
            if bank[*track].frame.abs_diff(frame) as f64 <= window {
                *distance = f64::INFINITY;
            }
        }
    }
    (ids, errors)
}

fn correction(
    bank: &[Neighbor],
    indices: [usize; 10],
    weights: [f64; 10],
    query: &[f64],
    measured: &[Vec<Point>],
    estimate: &[Point],
    spread: f64,
) -> Vec<Point> {
    let mut values = estimate.to_vec();
    if weights.iter().filter(|&&w| w > 0.0).count() < 4 {
        return values;
    }
    let offset: [Vec<_>; 10] = indices.map(|i| {
        bank[i]
            .features
            .iter()
            .zip(query)
            .map(|(x, y)| x - y)
            .collect()
    });
    let mean: Vec<_> = (0..query.len())
        .map(|j| offset.iter().zip(weights).map(|(x, w)| x[j] * w).sum())
        .collect();
    let root = weights.map(f64::sqrt);
    let weighted = std::array::from_fn::<_, 10, _>(|i| {
        offset[i]
            .iter()
            .zip(&mean)
            .map(|(v, m)| (v - m) * root[i])
            .collect::<Vec<_>>()
    });
    let gram: Vec<_> = (0..10)
        .map(|i| {
            (0..10)
                .map(|j| dot(&weighted[i], &weighted[j]) + if i == j { 0.045 } else { 0.0 })
                .collect()
        })
        .collect();
    let Some(factor) = chol_factor(gram) else {
        return values;
    };
    let coordinates: [f64; 10] = std::array::from_fn(|i| -dot(&mean, &weighted[i]));
    for (track, point) in values.iter_mut().enumerate() {
        let residual: Vec<_> = indices
            .into_iter()
            .zip(root)
            .map(|(index, weight)| {
                scale(
                    sub(measured[bank[index].frame][track], estimate[track]),
                    weight,
                )
            })
            .collect();
        let beta = chol_apply(&factor, residual);
        let delta = beta
            .into_iter()
            .zip(coordinates)
            .fold([0.0; 3], |sum, (p, w)| add(sum, scale(p, w)));
        *point = add(*point, delta.map(|x| x.clamp(-spread, spread)));
    }
    values
}

pub(super) fn search(
    base: &[Vec<f64>],
    measured: &[Vec<Point>],
    rec: &[usize],
    query: &[usize],
    fps: f64,
    phase: bool,
    ridge: bool,
    width: usize,
) -> (Vec<Vec<Point>>, Vec<Vec<Point>>) {
    let rates: &[f64] = if phase { &[1.0, 0.8, 1.25] } else { &[1.0] };
    let bank: Vec<_> = rates
        .iter()
        .flat_map(|&rate| {
            rec.iter().map(move |&frame| Neighbor {
                frame,
                features: features(base, frame, phase, fps, rate),
            })
        })
        .filter(|row| row.features.iter().all(|v| v.is_finite()))
        .collect();
    let blank = || vec![MISSING; measured[0].len()];
    if bank.len() < 12 || bank[0].features.is_empty() {
        let average = vec![blank(); query.len()];
        return (average.clone(), if ridge { average } else { Vec::new() });
    }
    let block_size = query.len().div_ceil(width.min(8)).max(1);
    let blocks: Vec<_> = query.chunks(block_size).collect();
    let parts = crate::par::par_map_at_most(&blocks, width, |block| {
        let mut distances = Vec::with_capacity(bank.len());
        block
            .iter()
            .map(|&frame| {
                let incoming = features(base, frame, phase, fps, 1.0);
                let mut average = blank();
                if incoming.iter().any(|x| !x.is_finite()) {
                    return (average, if ridge { blank() } else { Vec::new() });
                }
                let (ids, distances_used) =
                    closest(&bank, &incoming, (0.065 * fps).max(1.0), &mut distances);
                let weights = distances_used.map(|x| (x + 0.012).recip());
                let total: f64 = weights.iter().sum();
                let weights = weights.map(|w| w / total);
                for (i, point) in average.iter_mut().enumerate() {
                    *point = ids.into_iter().zip(weights).fold([0.0; 3], |sum, (r, w)| {
                        add(sum, scale(measured[bank[r].frame][i], w))
                    });
                }
                let corrected = if ridge {
                    let spread = average
                        .iter()
                        .enumerate()
                        .map(|(i, &point)| {
                            ids.into_iter()
                                .zip(weights)
                                .map(|(r, w)| {
                                    let [a, b, c] = sub(measured[bank[r].frame][i], point);
                                    w * (a * a + b * b + c * c)
                                })
                                .sum::<f64>()
                                .sqrt()
                        })
                        .fold(0.0, f64::max);
                    correction(&bank, ids, weights, &incoming, measured, &average, spread)
                } else {
                    Vec::new()
                };
                (average, corrected)
            })
            .collect::<Vec<_>>()
    });
    parts.into_iter().flatten().unzip()
}

pub(super) fn resample(
    poses: &[Vec<Point>],
    query: &[usize],
    first: usize,
    stop: usize,
    rate: f64,
) -> Vec<Vec<Point>> {
    let mut result = vec![vec![MISSING; poses[0].len()]; stop - first];
    let sigma = 0.025 * rate;
    let radius = (4.0 * sigma + 0.5) as isize;
    let mut weights: Vec<_> = (-radius..=radius)
        .map(|k| (-0.5 / (sigma * sigma) * (k * k) as f64).exp())
        .collect();
    let normalizer = weights.iter().sum::<f64>();
    weights.iter_mut().for_each(|w| *w /= normalizer);
    let mut begin = 0;
    while begin < poses.len() {
        if !poses[begin].iter().all(|&point| finite(point)) {
            begin += 1;
            continue;
        }
        let mut end = begin + 1;
        while end < poses.len() && poses[end].iter().all(|&point| finite(point)) {
            end += 1;
        }
        let smooth: Vec<_> = (begin..end)
            .map(|i| {
                (0..poses[0].len())
                    .map(|track| {
                        (-radius..=radius)
                            .zip(&weights)
                            .fold([0.0; 3], |sum, (lag, &w)| {
                                let f = i.saturating_add_signed(lag).clamp(begin, end - 1);
                                add(sum, scale(poses[f][track], w))
                            })
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        let mut nearest = begin;
        for f in first.max(query[begin])..stop.min(query[end - 1] + 1) {
            while query[nearest] < f && nearest + 1 < end && query[nearest + 1] <= f {
                nearest += 1;
            }
            let left = &smooth[nearest - begin];
            if query[nearest] == f {
                result[f - first].clone_from(left);
                continue;
            }
            let right = &smooth[nearest + 1 - begin];
            let w = (f - query[nearest]) as f64 / (query[nearest + 1] - query[nearest]) as f64;
            for ((point, &l), &r) in result[f - first].iter_mut().zip(left).zip(right) {
                *point = add(l, scale(sub(r, l), w));
            }
        }
        begin = end;
    }
    result
}
