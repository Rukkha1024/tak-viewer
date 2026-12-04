//! Same-take relative donor motion with a measured-offset fallback.
use super::math::{add, norm, ridge, scale, sub};
use super::rows::Rows;
use super::{finite, Gap, Packet, Point, Prediction};
use std::collections::BTreeMap;

const CALIBRATION_ROWS: usize = 256;
const LOCAL_ROWS: usize = 16;
const DONOR_LIMIT: usize = 8;
const POOL_SIZE: usize = 24;
const MIN_FIT_ROWS: usize = 12;
const RIDGE_NOISE: f64 = 0.0015;
const MAX_ERROR: f64 = 0.028;
const ANCHOR_DECAY_S: f64 = 0.12;
const RADIUS_SLACK: f64 = 0.018;
const SINGLE_NEAR_S: f64 = 0.08;
const MIN_REHEARSALS: usize = 8;
const VALIDATION_BLOCKS: usize = 8;
const VALIDATION_QUANTILE: f64 = 0.90;

pub(super) fn sample_rows(rows: &[usize], limit: usize) -> Vec<usize> {
    if rows.len() <= limit {
        return rows.to_vec();
    }
    // Match linspace's floating step and exact last sample.
    let step = (rows.len() - 1) as f64 / (limit - 1) as f64;
    let mut picked: Vec<_> = (0..limit - 1)
        .map(|i| rows[(i as f64 * step) as usize])
        .collect();
    picked.push(rows[rows.len() - 1]);
    picked
}

pub(super) fn quantile(values: &mut [f64], q: f64) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let index = (values.len() - 1) as f64 * q;
    let low = index.floor() as usize;
    let fraction = index - low as f64;
    let (_, lower, upper) = values.select_nth_unstable_by(low, f64::total_cmp);
    let lower = *lower;
    let higher = if fraction == 0.0 {
        lower
    } else {
        *upper.iter().min_by(|a, b| a.total_cmp(b)).unwrap()
    };
    lower + (higher - lower) * fraction
}

pub(super) fn midpoint(points: &[Point]) -> Point {
    std::array::from_fn(|axis| {
        let mut values: Vec<_> = points.iter().map(|p| p[axis]).collect();
        quantile(&mut values, 0.5)
    })
}

fn calibration(observed: &Rows, gap: Gap) -> Vec<usize> {
    let mut rows = observed.linspace(CALIBRATION_ROWS);
    if observed.len() > CALIBRATION_ROWS {
        rows.extend(observed.before(gap.first, LOCAL_ROWS));
        rows.extend(observed.after(gap.stop, LOCAL_ROWS));
        rows.sort_unstable();
        rows.dedup();
    }
    rows
}

fn pool(packet: &Packet, gap: Gap, sample: &[usize], visible: &[Rows]) -> Vec<usize> {
    let mut ranked = Vec::new();
    for (track, rows) in visible.iter().enumerate() {
        if track == gap.track || !rows.intersects(gap.first..gap.stop) {
            continue;
        }
        let mut distances: Vec<_> = sample
            .iter()
            .filter_map(|&row| {
                let donor = packet.at(row, track);
                if !finite(donor) {
                    return None;
                }
                // The frozen C1 donor ranking computes its distances in f32.
                let target = packet.at(row, gap.track);
                let d: [f32; 3] = std::array::from_fn(|k| donor[k] as f32 - target[k] as f32);
                Some(((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()) as f64)
            })
            .collect();
        if !distances.is_empty() {
            let joint = distances.len();
            let median = quantile(&mut distances, 0.5) as f32;
            for distance in &mut distances {
                *distance = (*distance as f32 - median).abs() as f64;
            }
            let scatter = quantile(&mut distances, 0.5) as f32;
            let score = (scatter + 0.03_f32 * median) as f64 + RIDGE_NOISE / (joint as f64).sqrt();
            ranked.push((joint < MIN_FIT_ROWS, score, track));
        }
    }
    ranked.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    ranked.truncate(POOL_SIZE);
    ranked.into_iter().map(|(_, _, track)| track).collect()
}

fn features(packet: &Packet, row: usize, donors: &[usize]) -> Vec<f64> {
    let origin = packet.at(row, donors[0]);
    donors[1..]
        .iter()
        .flat_map(|&track| sub(packet.at(row, track), origin))
        .collect()
}

pub(super) struct CenteredFit {
    center: Vec<f64>,
    pub(super) mean: Point,
    coefficients: Vec<Point>,
}

impl CenteredFit {
    pub(super) fn new(x: &[Vec<f64>], y: &[Point], noise: f64) -> Option<Self> {
        let center = Self::feature_center(x)?;
        let centered: Vec<_> = x.iter().map(|v| centered_row(v, &center)).collect();
        Self::from_centered(center, &centered, y, noise)
    }

    pub(super) fn feature_center(x: &[Vec<f64>]) -> Option<Vec<f64>> {
        let count = x.len() as f64;
        let mut center = vec![0.0; x.first()?.len()];
        for row in x {
            for (sum, value) in center.iter_mut().zip(row) {
                *sum += value;
            }
        }
        for value in &mut center {
            *value /= count;
        }
        Some(center)
    }

    pub(super) fn from_centered(center: Vec<f64>, x: &[Vec<f64>], y: &[Point], noise: f64) -> Option<Self> {
        let count = x.len() as f64;
        let mean = scale(y.iter().copied().fold([0.0; 3], add), 1.0 / count);
        let offsets: Vec<_> = y.iter().map(|&v| sub(v, mean)).collect();
        let coefficients = ridge(x, &offsets, count * noise * noise)?;
        Some(Self {
            center,
            mean,
            coefficients,
        })
    }

    pub(super) fn center(&self, values: &[f64]) -> Vec<f64> {
        centered_row(values, &self.center)
    }

    pub(super) fn linear(&self, centered: &[f64]) -> Point {
        centered
            .iter()
            .zip(&self.coefficients)
            .fold([0.0; 3], |out, (&x, &c)| add(out, scale(c, x)))
    }

    fn estimate(&self, values: &[f64]) -> Point {
        add(self.mean, self.linear(&self.center(values)))
    }
}

pub(super) fn centered_row(row: &[f64], center: &[f64]) -> Vec<f64> {
    row.iter()
        .zip(center)
        .map(|(value, mean)| value - mean)
        .collect()
}

fn anchored_error(rows: &[usize], residual: &[Point], gap: Gap) -> f64 {
    if !gap
        .first
        .checked_sub(1)
        .is_some_and(|row| rows.binary_search(&row).is_ok())
        || rows.binary_search(&gap.stop).is_err()
    {
        return f64::INFINITY;
    }
    let half = (gap.len() + 1) as f64 / 2.0;
    let mut errors = Vec::new();
    for (i, &row) in rows.iter().enumerate() {
        let left = rows.partition_point(|&r| r as f64 <= row as f64 - half);
        let right = rows.partition_point(|&r| (r as f64) < row as f64 + half);
        if left == 0 || right == rows.len() {
            continue;
        }
        let left = left - 1;
        let span = rows[right] - rows[left];
        if span as f64 <= 3.0 * half + 2.0 {
            let u = (row - rows[left]) as f64 / span as f64;
            let estimate = add(scale(residual[left], 1.0 - u), scale(residual[right], u));
            errors.push(norm(sub(residual[i], estimate)));
        }
    }
    if errors.len() < MIN_REHEARSALS {
        return f64::INFINITY;
    }
    quantile(&mut errors, VALIDATION_QUANTILE)
}

struct Calibration {
    donors: Vec<usize>,
    fit: Option<CenteredFit>,
    offset: Point,
    radius: (f64, f64),
    ends: Vec<(usize, Point)>,
    tau: f64,
}

impl Calibration {
    fn delta(&self, packet: &Packet, row: usize) -> Point {
        let mut value = self.fit.as_ref().map_or(self.offset, |fit| {
            fit.estimate(&features(packet, row, &self.donors))
        });
        for (i, &(frame, error)) in self.ends.iter().enumerate() {
            let distance = row.abs_diff(frame) as f64;
            let mut weight = (-distance / self.tau).exp();
            if self.ends.len() == 2 {
                let other = row.abs_diff(self.ends[1 - i].0) as f64;
                weight *= other / (distance + other);
            }
            value = add(value, scale(error, weight));
        }
        value
    }
}

fn calibrate(
    packet: &Packet,
    gap: Gap,
    sample: &[usize],
    peers: Vec<usize>,
) -> Option<Calibration> {
    let mut rows = sample.to_vec();
    let mut donors = Vec::new();
    for &peer in &peers {
        let common: Vec<_> = rows
            .iter()
            .copied()
            .filter(|&r| finite(packet.at(r, peer)))
            .collect();
        if common.len() >= MIN_FIT_ROWS {
            rows = common;
            donors.push(peer);
            if donors.len() == DONOR_LIMIT {
                break;
            }
        }
    }
    if donors.is_empty() {
        let peer = *peers.first()?;
        donors.push(peer);
        rows.retain(|&r| finite(packet.at(r, peer)));
    }
    if rows.is_empty() {
        return None;
    }
    let offsets: Vec<_> = rows
        .iter()
        .map(|&r| sub(packet.at(r, gap.track), packet.at(r, donors[0])))
        .collect();
    let offset = midpoint(&offsets);
    let mut fit = None;
    let mut tau = packet.fps * ANCHOR_DECAY_S;
    if donors.len() >= 2 {
        let design: Vec<_> = rows.iter().map(|&r| features(packet, r, &donors)).collect();
        let training: Vec<_> = (0..rows.len())
            .filter(|i| (i * VALIDATION_BLOCKS / rows.len()) % 2 == 0)
            .collect();
        let train_x: Vec<_> = training.iter().map(|&i| design[i].clone()).collect();
        let train_y: Vec<_> = training.iter().map(|&i| offsets[i]).collect();
        if let Some(probe) = CenteredFit::new(&train_x, &train_y, RIDGE_NOISE) {
            let residual: Vec<_> = design
                .iter()
                .zip(&offsets)
                .map(|(x, &y)| sub(y, probe.estimate(x)))
                .collect();
            let mut validation: Vec<_> = residual
                .iter()
                .enumerate()
                .filter_map(|(i, &r)| {
                    ((i * VALIDATION_BLOCKS / rows.len()) % 2 != 0).then(|| norm(r))
                })
                .collect();
            let reliable = quantile(&mut validation, VALIDATION_QUANTILE) <= MAX_ERROR;
            let anchored = !reliable && anchored_error(&rows, &residual, gap) <= MAX_ERROR;
            if reliable || anchored {
                fit = CenteredFit::new(&design, &offsets, RIDGE_NOISE);
                if anchored && fit.is_some() {
                    tau = f64::INFINITY;
                }
            }
        }
    }
    if fit.is_none() {
        donors.truncate(1);
        let stable = rows.len() >= MIN_FIT_ROWS
            && quantile(
                &mut offsets
                    .iter()
                    .map(|&p| norm(sub(p, offset)))
                    .collect::<Vec<_>>(),
                VALIDATION_QUANTILE,
            ) <= MAX_ERROR;
        let near = gap.len() as f64 <= (packet.fps * SINGLE_NEAR_S).max(1.0)
            && (gap
                .first
                .checked_sub(1)
                .is_some_and(|r| rows.binary_search(&r).is_ok())
                || rows.binary_search(&gap.stop).is_ok());
        if !stable && !near {
            return None;
        }
    }
    let (min, max) = offsets
        .iter()
        .map(|&p| norm(p))
        .fold((f64::INFINITY, 0.0_f64), |(small, large), value| {
            (small.min(value), large.max(value))
        });
    let left = rows.partition_point(|&r| r < gap.first);
    let right = rows.partition_point(|&r| r < gap.stop);
    let ends = [left.checked_sub(1), (right < rows.len()).then_some(right)]
        .into_iter()
        .flatten()
        .map(|i| {
            let guess = fit
                .as_ref()
                .map_or(offset, |m| m.estimate(&features(packet, rows[i], &donors)));
            (rows[i], sub(offsets[i], guess))
        })
        .collect();
    Some(Calibration {
        donors,
        fit,
        offset,
        radius: ((min - RADIUS_SLACK).max(0.0), max + RADIUS_SLACK),
        ends,
        tau,
    })
}

pub(super) fn fill(packet: &Packet, visible: &[Rows], gap: Gap) -> Prediction {
    let mut output = Prediction::empty(gap.len());
    let observed = &visible[gap.track];
    if observed.is_empty() {
        return output;
    }
    let sample = calibration(observed, gap);
    let pool = pool(packet, gap, &sample, visible);
    let mut groups = BTreeMap::<u32, Vec<usize>>::new();
    for row in gap.first..gap.stop {
        let bits = pool.iter().enumerate().fold(0, |bits, (i, &track)| {
            bits | (u32::from(finite(packet.at(row, track))) << i)
        });
        if bits != 0 {
            groups.entry(bits).or_default().push(row);
        }
    }
    for (bits, rows) in groups {
        let peers = pool
            .iter()
            .enumerate()
            .filter_map(|(i, &track)| (bits & (1 << i) != 0).then_some(track))
            .collect();
        let Some(model) = calibrate(packet, gap, &sample, peers) else {
            continue;
        };
        for row in rows {
            let index = row - gap.first;
            let delta = model.delta(packet, row);
            if (model.radius.0..=model.radius.1).contains(&norm(delta)) {
                output.xyz[index] =
                    add(packet.at(row, model.donors[0]), delta).map(|v| v as f32 as f64);
            }
        }
    }
    output
}
