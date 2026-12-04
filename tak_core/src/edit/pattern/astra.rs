//! Same-take donor regression, coordinate frames, and rehearsal-weighted routing.
use super::c1::{centered_row, midpoint, quantile, sample_rows, CenteredFit};
use super::e1::{handover, rehearsals};
use super::math::{add, chol_apply, chol_factor, cross, dot, norm, scale, sub};
use super::rows::Rows;
use super::{c1, finite, Gap, Packet, Point, Prediction, MISSING};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

const CAL_ROWS: usize = 288;
const RANK_ROWS: usize = 240;
const MAX_DONORS: usize = 12;
const RANK_DISTANCE: f64 = 0.025;
const CONTEXT_SECONDS: f64 = 0.065;
const CONTEXT_WEIGHT: f64 = 0.55;
const POSITION_WEIGHT: f64 = 0.08;
const MIN_JOINT: usize = 12;
const RIDGE_NOISE: f64 = 0.0008;
const KERNEL_NOISE: f64 = 0.0025;
const BANDWIDTH: f64 = 0.48;
const FRAME_POOL: usize = 5;
const FRAME_ROWS: usize = 90;
const MIN_TRIANGLE: f64 = 0.008;
const JOIN_SECONDS: f64 = 0.13;
const SLOPE_SECONDS: f64 = 0.024;
const SLOPE_DECAY: f64 = 0.065;
const MIN_ERROR: f64 = 0.00025;
const REHEARSAL_FRACTION: f64 = 0.20;
const FALLBACK: [usize; 4] = [0, 2, 3, 1];

struct Observations<'a> {
    packet: &'a Packet,
    // Apply the rehearsal mask to lagged features as well as the query rows.
    erased: Option<(usize, Vec<Vec<bool>>)>,
}

impl Observations<'_> {
    fn at(&self, row: usize, donor: usize) -> Point {
        let erased = self
            .erased
            .as_ref()
            .and_then(|(start, masks)| row.checked_sub(*start).and_then(|i| masks.get(i)));
        if erased.is_some_and(|mask| !mask[donor]) {
            return MISSING;
        }
        self.packet.at(row, donor)
    }

    fn visible(&self, row: usize) -> Vec<bool> {
        (0..self.packet.tracks())
            .map(|j| finite(self.at(row, j)))
            .collect()
    }
}

fn context_frames(fps: f64, seconds: f64) -> usize {
    ((fps * seconds).round_ties_even() as usize).max(1)
}

fn feature_row(p: &Observations<'_>, ids: &[usize], row: usize) -> (Vec<f64>, Point) {
    let origin = p.at(row, ids[0]);
    let lag = context_frames(p.packet.fps, CONTEXT_SECONDS);
    let mut feat = Vec::with_capacity(9 * ids.len() + 3);
    for &id in ids {
        feat.extend(sub(p.at(row, id), origin));
    }
    feat.extend(scale(origin, POSITION_WEIGHT));
    for frame in [
        row.saturating_sub(lag),
        row.saturating_add(lag).min(p.packet.frames - 1),
    ] {
        for &id in ids {
            let shifted = p.at(frame, id);
            let here = p.at(row, id);
            feat.extend(std::array::from_fn::<_, 3, _>(|k| {
                if shifted[k].is_finite() {
                    CONTEXT_WEIGHT * (shifted[k] - here[k])
                } else {
                    0.0
                }
            }));
        }
    }
    (feat, origin)
}

fn squared_distance(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

#[derive(PartialEq, Eq, Hash)]
struct KernelKey {
    ids: Vec<usize>,
    train: Vec<usize>,
    obscured_lags: Vec<(usize, u16)>,
}

struct KernelModel {
    x: Vec<Vec<f64>>,
    origins: Vec<Point>,
    center: Vec<f64>,
    factor: Vec<Vec<f64>>,
    denominator: f64,
}

type KernelEntry = Arc<OnceLock<Option<KernelModel>>>;

#[derive(Default)]
pub(super) struct KernelCache(Mutex<HashMap<KernelKey, KernelEntry>>);

impl KernelCache {
    fn entry(&self, p: &Observations<'_>, ids: &[usize], train: &[usize]) -> KernelEntry {
        let mut obscured_lags = Vec::new();
        if let Some((start, masks)) = &p.erased {
            let lag = context_frames(p.packet.fps, CONTEXT_SECONDS);
            for &frame in train {
                for row in [frame.saturating_sub(lag), frame.saturating_add(lag).min(p.packet.frames - 1)] {
                    let Some(mask) = row.checked_sub(*start).and_then(|i| masks.get(i)) else {
                        continue;
                    };
                    let bits = ids.iter().enumerate().fold(0, |bits, (i, &id)| {
                        bits | (u16::from(!mask[id]) << i)
                    });
                    if bits != 0 {
                        obscured_lags.push((row, bits));
                    }
                }
            }
            obscured_lags.sort_unstable();
            obscured_lags.dedup();
        }
        let key = KernelKey { ids: ids.to_vec(), train: train.to_vec(), obscured_lags };
        let mut cache = self.0.lock().unwrap();
        if let Some(entry) = cache.get(&key) {
            return entry.clone();
        }
        let entry = Arc::new(OnceLock::new());
        // Bound resident factor matrices within an edit, including when every
        // target has a different mask.
        if cache.len() < 16 {
            cache.insert(key, entry.clone());
        }
        entry
    }
}

fn kernel_model(p: &Observations<'_>, ids: &[usize], train: &[usize]) -> Option<KernelModel> {
    let (features, origins): (Vec<_>, Vec<_>) =
        train.iter().map(|&row| feature_row(p, ids, row)).unzip();
    let center = CenteredFit::feature_center(&features)?;
    let x: Vec<_> = features.iter().map(|row| centered_row(row, &center)).collect();
    let average_square = x
        .iter()
        .map(|row| row.iter().map(|x| x * x).sum::<f64>())
        .sum::<f64>()
        / x.len() as f64;
    let width = (average_square.sqrt() * BANDWIDTH).max(RIDGE_NOISE);
    let denominator = 2.0 * width * width;
    let similarity = |a: &[f64], b: &[f64]| (-squared_distance(a, b) / denominator).exp();
    let mut matrix = vec![vec![0.0; x.len()]; x.len()];
    for (i, a) in x.iter().enumerate() {
        for (j, b) in x.iter().take(i).enumerate() {
            let value = similarity(a, b);
            matrix[i][j] = value;
        }
        matrix[i][i] = 1.0 + KERNEL_NOISE;
    }
    let factor = chol_factor(matrix)?;
    Some(KernelModel { x, origins, center, factor, denominator })
}

fn kernel(
    p: &Observations<'_>,
    cache: &KernelCache,
    target: usize,
    ids: &[usize],
    train: &[usize],
    read: &[usize],
) -> Option<Vec<Point>> {
    let entry = cache.entry(p, ids, train);
    let model = entry.get_or_init(|| kernel_model(p, ids, train)).as_ref()?;
    let offsets: Vec<_> = train.iter().zip(&model.origins)
        .map(|(&r, &origin)| sub(p.at(r, target), origin))
        .collect();
    let fit = CenteredFit::from_centered(model.center.clone(), &model.x, &offsets, RIDGE_NOISE)?;
    let residuals: Vec<_> = model.x
        .iter()
        .zip(offsets)
        .map(|(row, y)| sub(sub(y, fit.mean), fit.linear(row)))
        .collect();
    let coefficients = chol_apply(&model.factor, residuals);
    Some(
        read.iter()
            .map(|&row| {
                let (features, origin) = feature_row(p, ids, row);
                let q = fit.center(&features);
                let correction = model.x
                    .iter()
                    .zip(&coefficients)
                    .fold([0.0; 3], |out, (a, &coef)| {
                        add(out, scale(coef, (-squared_distance(&q, a) / model.denominator).exp()))
                    });
                add(add(add(origin, fit.mean), fit.linear(&q)), correction)
            })
            .collect(),
    )
}

fn basis(p: &Observations<'_>, row: usize, [a, b, c]: [usize; 3]) -> (Point, [Point; 3], f64) {
    let origin = p.at(row, a);
    let u = sub(p.at(row, b), origin);
    let u = scale(u, norm(u).max(1e-12).recip());
    let n = cross(u, sub(p.at(row, c), origin));
    let height = norm(n);
    let n = scale(n, height.max(1e-12).recip());
    (origin, [u, cross(n, u), n], height)
}

fn as_stored(point: Point) -> Point {
    point.map(|v| v as f32 as f64)
}

fn local_frame(
    p: &Observations<'_>,
    target: usize,
    ids: &[usize],
    train: &[usize],
    read: &[usize],
) -> (Vec<Point>, bool) {
    let pick = sample_rows(train, FRAME_ROWS);
    let pool = &ids[..ids.len().min(FRAME_POOL)];
    let mut best: Option<(f64, [usize; 3], Point)> = None;
    for (i, &a) in pool.iter().enumerate() {
        for (j, &b) in pool.iter().enumerate().skip(i + 1) {
            for &c in &pool[j + 1..] {
                let triple = [a, b, c];
                let mut local = Vec::with_capacity(pick.len());
                for &row in &pick {
                    let (origin, axes, height) = basis(p, row, triple);
                    if height < MIN_TRIANGLE {
                        break;
                    }
                    let delta = sub(p.at(row, target), origin);
                    local.push(axes.map(|axis| dot(axis, delta)));
                }
                if local.len() != pick.len() {
                    continue;
                }
                let mid = midpoint(&local);
                let loss = local.iter().map(|&part| norm(sub(part, mid))).sum::<f64>()
                    / local.len() as f64;
                if best.is_none_or(|(previous, _, _)| loss < previous) {
                    best = Some((loss, triple, mid));
                }
            }
        }
    }
    if let Some((_, chosen, offset)) = best {
        let points = read
            .iter()
            .map(|&row| {
                let (origin, axes, height) = basis(p, row, chosen);
                if height < MIN_TRIANGLE {
                    return MISSING;
                }
                add(
                    origin,
                    axes.into_iter()
                        .zip(offset)
                        .fold([0.0; 3], |out, (axis, value)| add(out, scale(axis, value))),
                )
            })
            .collect();
        (points, false)
    } else {
        let donor = ids[0];
        let offsets: Vec<_> = train
            .iter()
            .map(|&row| as_stored(sub(p.at(row, target), p.at(row, donor))))
            .collect();
        let offset = as_stored(midpoint(&offsets));
        (
            read.iter()
                .map(|&row| as_stored(add(p.at(row, donor), offset)))
                .collect(),
            true,
        )
    }
}

fn join(
    raw: &[Point],
    p: &Observations<'_>,
    target: usize,
    times: &[usize],
    anchors: &[usize],
    flank: &[usize],
    stored: bool,
) -> Vec<Point> {
    let n = times.len();
    let mut output = raw[..n].to_vec();
    if anchors.is_empty() {
        return output;
    }
    let residuals: Vec<_> = flank
        .iter()
        .zip(&raw[n..])
        .map(|(&row, &guess)| {
            let residual = sub(p.at(row, target), guess);
            if stored {
                as_stored(residual)
            } else {
                residual
            }
        })
        .collect();
    let width = context_frames(p.packet.fps, SLOPE_SECONDS);
    for (i, &anchor) in anchors.iter().enumerate() {
        let at = flank.partition_point(|&row| row < anchor);
        let value = residuals[at];
        if !finite(value) {
            continue;
        }
        let before = anchor < times[0];
        let mut numerator = [0.0; 3];
        let mut denominator = 0.0;
        for (&row, &residual) in flank.iter().zip(&residuals) {
            if (if before { row <= anchor } else { row >= anchor })
                && row.abs_diff(anchor) <= width
                && finite(residual)
            {
                let lag = row as f64 - anchor as f64;
                let delta = sub(residual, value);
                let delta = if stored { as_stored(delta) } else { delta };
                numerator = add(numerator, scale(delta, lag));
                denominator += lag * lag;
            }
        }
        let slope = if denominator > 0.0 {
            scale(numerator, 1.0 / denominator)
        } else {
            [0.0; 3]
        };
        for (&row, point) in times.iter().zip(&mut output) {
            let weight = if anchors.len() == 2 {
                let f = ((row as f64 - anchors[0] as f64) / (anchors[1] - anchors[0]) as f64)
                    .clamp(0.0, 1.0);
                if i == 0 {
                    1.0 - f
                } else {
                    f
                }
            } else {
                1.0
            };
            let dt = row as f64 - anchor as f64;
            let d = dt.abs() / p.packet.fps;
            let adjust = add(
                scale(value, (-(d / JOIN_SECONDS).powi(2)).exp()),
                scale(slope, dt * (-(d / SLOPE_DECAY).powi(2)).exp()),
            );
            *point = add(*point, scale(adjust, weight));
            if stored {
                *point = as_stored(*point);
            }
        }
    }
    output
}

fn proposals(
    p: &Observations<'_>,
    cache: &KernelCache,
    visible: &[Rows],
    gap: Gap,
    observed: &Rows,
    times: &[usize],
    masks: &[Vec<bool>],
) -> Vec<[Point; 2]> {
    let mut output = vec![[MISSING; 2]; times.len()];
    if observed.is_empty() {
        return output;
    }
    let mut masks_by_rows = BTreeMap::<&[bool], Vec<usize>>::new();
    for (i, mask) in masks.iter().enumerate() {
        masks_by_rows.entry(mask).or_default().push(i);
    }
    let mut rank = Vec::new();
    for id in 0..p.packet.tracks() {
        if !masks_by_rows.keys().any(|mask| mask[id]) {
            continue;
        }
        // Every rehearsal training row is outside its erased interval.
        let common = observed.overlap(&visible[id]);
        if common.is_empty() {
            continue;
        }
        let ranked = common.linspace(RANK_ROWS);
        let mut distances: Vec<_> = ranked
            .iter()
            .map(|&row| norm(sub(p.at(row, gap.track), p.at(row, id))))
            .collect();
        let median = quantile(&mut distances, 0.5);
        for distance in &mut distances {
            *distance = (*distance - median).abs();
        }
        let score = quantile(&mut distances, 0.5) + RANK_DISTANCE * median;
        rank.push((score, id));
    }
    rank.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    // Different masks can select the same donor set and share one fit.
    let mut groups = BTreeMap::<Vec<usize>, (Rows, Vec<usize>)>::new();
    for (mask, rows) in masks_by_rows {
        let mut joint = observed.clone();
        let mut ids = Vec::new();
        for &(_, id) in &rank {
            if !mask[id] {
                continue;
            }
            let common = joint.overlap(&visible[id]);
            if common.len() >= MIN_JOINT || (ids.is_empty() && !common.is_empty()) {
                ids.push(id);
                joint = common;
            }
            if ids.len() == MAX_DONORS {
                break;
            }
        }
        if !ids.is_empty() {
            groups
                .entry(ids)
                .or_insert_with(|| (joint, Vec::new()))
                .1
                .extend(rows);
        }
    }
    let mut signature = vec![usize::MAX; times.len()];
    for (sig, (ids, (joint, mut indices))) in groups.into_iter().enumerate() {
        indices.sort_unstable();
        let times: Vec<_> = indices.iter().map(|&i| times[i]).collect();
        let width = context_frames(p.packet.fps, SLOPE_SECONDS) + 1;
        let mut flank = joint.before(gap.first, width);
        let after = joint.after(gap.stop, width);
        let anchors: Vec<_> = flank.last().into_iter().chain(after.first()).copied().collect();
        flank.extend(after);
        let train = joint.linspace(CAL_ROWS);
        let read: Vec<_> = times.iter().chain(&flank).copied().collect();
        let raw = kernel(p, cache, gap.track, &ids, &train, &read);
        let (rigid, stored) = local_frame(p, gap.track, &ids, &train, &read);
        let kernel = raw.map_or_else(
            || vec![MISSING; times.len()],
            |raw| join(&raw, p, gap.track, &times, &anchors, &flank, false),
        );
        let rigid = join(&rigid, p, gap.track, &times, &anchors, &flank, stored);
        for (i, (kernel, rigid)) in indices.into_iter().zip(kernel.into_iter().zip(rigid)) {
            output[i] = [kernel, rigid];
            signature[i] = sig;
        }
    }
    let counts: Vec<_> = masks
        .iter()
        .map(|mask| mask.iter().filter(|&&m| m).count())
        .collect();
    for method in 0..2 {
        let points: Vec<_> = output.iter().map(|row| row[method]).collect();
        let joined = handover(&points, &signature, &counts, p.packet.fps);
        for (row, point) in output.iter_mut().zip(joined) {
            row[method] = point;
        }
    }
    output
}

pub(super) fn kernel_component(
    packet: &Packet, cache: &KernelCache, visible: &[Rows], gap: Gap,
) -> Vec<Point> {
    let source = Observations { packet, erased: None };
    let times: Vec<_> = (gap.first..gap.stop).collect();
    let masks: Vec<_> = times.iter().map(|&r| source.visible(r)).collect();
    proposals(&source, cache, visible, gap, &visible[gap.track], &times, &masks)
        .into_iter().map(|[kernel, _]| as_stored(kernel)).collect()
}

fn alternatives(
    packet: &Packet,
    cache: &KernelCache,
    visible: &[Rows],
    gap: Gap,
    observed: &Rows,
) -> (Vec<[Point; 2]>, [f64; 2], usize) {
    let source = Observations {
        packet,
        erased: None,
    };
    let times: Vec<_> = (gap.first..gap.stop).collect();
    let masks: Vec<_> = times.iter().map(|&r| source.visible(r)).collect();
    let values = proposals(&source, cache, visible, gap, observed, &times, &masks);
    let mut errors = [0.0; 2];
    let mut counts = [0; 2];
    let mut widest = 0;
    for (mut test, mut training) in rehearsals(observed, gap.first, gap.stop)
        .into_iter()
        .take(2)
    {
        let width = test
            .len()
            .min(((observed.len() as f64 * REHEARSAL_FRACTION).round_ties_even() as usize).max(1));
        if width < test.len() {
            let start = if gap.first != 0 && gap.stop < packet.frames {
                (test.len() - width) / 2
            } else if gap.first != 0 {
                test.len() - width
            } else {
                0
            };
            let first = test.start + start;
            test = first..first + width;
            let has_left = observed.first().is_some_and(|r| r < gap.first);
            let has_right = observed.last().is_some_and(|r| r >= gap.stop);
            training = observed.outside(has_left.then_some(test.start),
                                        has_right.then_some(test.end));
        }
        let test: Vec<_> = test.collect();
        let gate: Vec<_> = test
            .iter()
            .enumerate()
            .map(|(i, &r)| {
                let mut mask = masks[i * gap.len() / test.len()].clone();
                for (j, visible) in mask.iter_mut().enumerate() {
                    *visible &= finite(packet.at(r, j));
                }
                for &j in &packet.selected {
                    mask[j] = false;
                }
                mask[gap.track] = false;
                mask
            })
            .collect();
        let trial_gap = Gap {
            track: gap.track,
            first: test[0],
            stop: test[width - 1] + 1,
        };
        let trial = Observations {
            packet,
            erased: Some((trial_gap.first, gate)),
        };
        let gate = &trial.erased.as_ref().unwrap().1;
        let fit = proposals(&trial, cache, visible, trial_gap, &training, &test, gate);
        for (&row, estimates) in test.iter().zip(fit) {
            for (method, value) in estimates.into_iter().enumerate() {
                let error = norm(sub(value, packet.at(row, gap.track)));
                if error.is_finite() {
                    errors[method] += error;
                    counts[method] += 1;
                }
            }
        }
        widest = widest.max(width);
    }
    let errors = std::array::from_fn(|i| {
        if counts[i] == 0 {
            f64::NAN
        } else {
            errors[i] / counts[i] as f64
        }
    });
    (values, errors, widest)
}

fn profile(
    ms: f64,
    available: usize,
    context: usize,
    one_side: bool,
    width: usize,
    risks: [f64; 4],
) -> [f64; 4] {
    let (mut prior, adjusted_from) = if ms <= 250.0 && one_side {
        ([1.0, 0.0, 0.0, 0.0], 4)
    } else if ms > 250.0 && ms <= 750.0 && one_side {
        ([0.40, 0.10, 0.50, 0.0], 4)
    } else if ms > 2000.0 && available <= 2 {
        ([0.22, 0.06, 0.52, 0.20], 2)
    } else if ms > 2000.0 && (context as f64) < (width as f64 * 0.20).max(1.0) {
        ([0.25, 0.15, 0.40, 0.20], 4)
    } else {
        ([0.26, 0.04, 0.50, 0.20], 0)
    };
    if adjusted_from < 4 && risks[adjusted_from..].iter().all(|r| r.is_finite()) {
        let total = prior[adjusted_from..].iter().sum::<f64>();
        for (weight, &risk) in prior[adjusted_from..]
            .iter_mut()
            .zip(&risks[adjusted_from..])
        {
            *weight /= risk.max(MIN_ERROR).powi(2);
        }
        let updated = prior[adjusted_from..].iter().sum::<f64>();
        for weight in &mut prior[adjusted_from..] {
            *weight = *weight * total / updated;
        }
    }
    prior
}

fn blend(values: [Point; 4], mut weights: [f64; 4]) -> Option<(Point, [f64; 4])> {
    for (weight, &point) in weights.iter_mut().zip(&values) {
        if !finite(point) {
            *weight = 0.0;
        }
    }
    if weights.iter().sum::<f64>() == 0.0 {
        let arm = FALLBACK.into_iter().find(|&i| finite(values[i]))?;
        weights[arm] = 1.0;
    }
    let total = weights.iter().sum::<f64>();
    let mut point = [0.0; 3];
    for (weight, value) in weights.iter_mut().zip(values) {
        *weight /= total;
        if *weight > 0.0 {
            point = add(point, scale(value, *weight));
        }
    }
    Some((point, weights))
}

pub(super) fn fill(packet: &Packet, cache: &KernelCache, visible: &[Rows], gap: Gap, base: &Prediction) -> Prediction {
    let mut result = Prediction::empty(gap.len());
    if gap.len() == 0 {
        return result;
    }
    let observed = &visible[gap.track];
    let c1 = c1::fill(packet, visible, gap);
    let (alternatives, errors, width) = alternatives(packet, cache, visible, gap, observed);
    let base_error = base.error.unwrap_or(f64::NAN);
    let risks = [base_error, base_error, errors[0], errors[1]];
    // Keep the incumbent's profile rounding separate from the outer policy's cutoff.
    let duration_ms = (1000.0 * gap.len() as f64 / packet.fps).round_ties_even();
    let both_ends = gap.first > 0
        && gap.stop < packet.frames
        && finite(packet.at(gap.first - 1, gap.track))
        && finite(packet.at(gap.stop, gap.track));
    let mut active = [0.0; 4];
    let mut disagreement = 0.0;
    let mut placed = 0;
    for (i, [kernel, local]) in alternatives.into_iter().enumerate() {
        let available = (0..packet.tracks())
            .filter(|&j| finite(packet.at(gap.first + i, j)))
            .count();
        let values = [base.xyz[i], c1.xyz[i], kernel, local];
        let prior = profile(
            duration_ms,
            available,
            observed.len(),
            !both_ends,
            gap.len(),
            risks,
        );
        if let Some((point, weights)) = blend(values, prior) {
            result.xyz[i] = as_stored(point);
            placed += 1;
            for method in 0..4 {
                if weights[method] > 0.0 {
                    active[method] += weights[method];
                    disagreement += weights[method] * norm(sub(values[method], point));
                }
            }
        }
    }
    if placed > 0 {
        let (mut sum, mut weight) = (0.0, 0.0);
        for (risk, used) in risks.into_iter().zip(active) {
            if risk.is_finite() && used > 0.0 {
                sum += risk * used;
                weight += used;
            }
        }
        let spread = disagreement / placed as f64;
        let estimate = if weight > 0.0 { sum / weight } else { spread };
        result.error = Some(estimate.max(spread).max(MIN_ERROR));
    }
    result.rehearsal_frames = width;
    result
}
