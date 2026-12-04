//! Same-take marker relations from the frozen E1 procedure.

mod evaluate;

use super::math::{add, norm, scale, sub};
use super::rows::Rows;
use super::{finite, Gap, Packet, Point, Prediction, MISSING};
use evaluate::{Calibration, FitCache};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

const SHORT_SECONDS: f64 = 0.5;
const FULL_TAPER_SECONDS: f64 = 1.0;
const HANDOVER_SECONDS: f64 = 0.08;
const STEP_SAMPLES: usize = 3;
const CAL_ROWS: usize = 640;
const RANK_ROWS: usize = 200;
const DONORS: usize = 8;
const RIGID_DONORS: usize = 4;
const RIGID_POOL: usize = 16;
const JOINT_ROWS: usize = 16;
const RANK_DISTANCE: f64 = 0.025;
const NOISE: f64 = 0.0015;
const BLEND_FLOOR: f64 = 0.0003;
const EPS: f64 = 1e-12;

const METHODS: usize = 4;
const SHORT_WEIGHTS: [f64; METHODS] = [0.0, 0.0, 0.5, 0.5];
type Candidates = [[Point; METHODS]; 2];

// First the linear residual join, then the tapered join. In each are the
// rigid, affine, local affine and motion-feature estimates.
struct Proposals {
    xyz: Vec<Candidates>,
    signatures: Vec<Signature>,
    hints: Vec<f64>,
    donors: Vec<DonorGroup>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Signature {
    Missing,
    Bridge(usize),
    Joint(usize),
}

struct DonorGroup {
    outputs: Vec<usize>,
    rigid: Vec<usize>,
    fitted: Vec<usize>,
}

fn median(mut sample: Vec<f64>) -> f64 {
    if sample.is_empty() || sample.iter().any(|v| v.is_nan()) {
        return f64::NAN;
    }
    let middle = sample.len() / 2;
    let even = sample.len() % 2 == 0;
    let (lower, upper_middle, _) = sample.select_nth_unstable_by(middle, f64::total_cmp);
    if even {
        (lower.iter().copied().max_by(f64::total_cmp).unwrap() + *upper_middle) * 0.5
    } else {
        *upper_middle
    }
}

fn median_point(sample: &[Point]) -> Point {
    std::array::from_fn(|axis| median(sample.iter().map(|p| p[axis]).collect()))
}

pub(super) struct Relations<'a> {
    pub(super) visible: &'a [Rows],
    pair_rank: RankCache,
    fits: FitCache,
    columns: Option<&'a [usize]>,
    uid_ranks: Vec<usize>,
}

#[derive(Clone)]
pub(super) struct RankCache(Arc<[OnceLock<f64>]>);

impl RankCache {
    pub(super) fn new(tracks: usize) -> Self {
        // Ten or more targets can reuse most unordered pairs. Keep the table
        // bounded even in a take with many short-lived unlabeled tracks.
        let count = if tracks <= 128 {
            tracks * tracks.saturating_sub(1) / 2
        } else {
            0
        };
        Self((0..count).map(|_| OnceLock::new()).collect())
    }

    pub(super) fn relations<'a>(&self, visible: &'a [Rows]) -> Relations<'a> {
        Relations { visible, pair_rank: self.clone(), fits: FitCache::default(), columns: None, uid_ranks: Vec::new() }
    }

    pub(super) fn warm(&self, packet: &Packet, visible: &[Rows]) {
        if self.0.is_empty() { return; }
        for (hi, rows) in visible.iter().enumerate() {
            for (lo, other) in visible[..hi].iter().enumerate() {
                self.0[hi * (hi - 1) / 2 + lo]
                    .get_or_init(|| pair_score(packet, lo, hi, other, rows));
            }
        }
    }

    pub(super) fn reuse(&self, prior: &Self, old_columns: &[Option<usize>]) {
        for (hi, old_hi) in old_columns.iter().copied().enumerate() {
            let Some(old_hi) = old_hi else { continue };
            for (lo, old_lo) in old_columns[..hi].iter().copied().enumerate() {
                let Some(old_lo) = old_lo.filter(|&old_lo| old_lo < old_hi) else { continue };
                if let Some(&rank) = prior.0[old_hi * (old_hi - 1) / 2 + old_lo].get() {
                    let _ = self.0[hi * (hi - 1) / 2 + lo].set(rank);
                }
            }
        }
    }
}

fn pair_score(p: &Packet, track: usize, target: usize, other: &Rows, rows: &Rows) -> f64 {
    let shared = rows.overlap(other);
    if shared.is_empty() { return f64::INFINITY; }
    let distances: Vec<_> = shared.spaced(RANK_ROWS).into_iter()
        .map(|row| norm(sub(p.at(row, track), p.at(row, target))))
        .collect();
    let centre = median(distances.clone());
    let count = distances.len() as f64;
    let variation = median(distances.into_iter().map(|d| (d - centre).abs()).collect());
    variation + RANK_DISTANCE * centre + NOISE / count.sqrt()
}

impl<'a> Relations<'a> {
    pub(super) fn with_uid_order(mut self, columns: &'a [usize]) -> Self {
        self.columns = Some(columns);
        self.uid_ranks.resize(columns.len(), 0);
        for (rank, &track) in columns.iter().enumerate() {
            self.uid_ranks[track] = rank;
        }
        self
    }

    fn uid_rank(&self, track: usize) -> usize {
        self.uid_ranks.get(track).copied().unwrap_or(track)
    }

    fn columns(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.visible.len()).map(|i| self.columns.map_or(i, |columns| columns[i]))
    }

    #[cfg(test)]
    pub(super) fn new(visible: &'a [Rows]) -> Self {
        RankCache::new(visible.len()).relations(visible)
    }

    pub(super) fn ranks(&self, p: &Packet, target: usize, rows: &Rows) -> Vec<f64> {
        (0..p.tracks())
            .map(|track| {
                if track == target {
                    return f64::INFINITY;
                }
                let score = || pair_score(p, track, target, &self.visible[track], rows);
                if !self.pair_rank.0.is_empty() && std::ptr::eq(rows, &self.visible[target]) {
                    let hi = target.max(track);
                    let lo = target.min(track);
                    *self.pair_rank.0[hi * (hi - 1) / 2 + lo].get_or_init(score)
                } else {
                    score()
                }
            })
            .collect()
    }
}

pub(super) fn choose(
    p: &Packet,
    relations: &Relations<'_>,
    rows: &Rows,
    peers: &[usize],
    scores: &[f64],
    rigid: bool,
) -> Vec<usize> {
    let mut order: Vec<_> = peers
        .iter()
        .copied()
        .filter(|&j| scores[j].is_finite())
        .collect();
    let rank = |track| relations.uid_rank(track);
    order.sort_unstable_by(|&i, &j| scores[i].total_cmp(&scores[j]).then_with(|| rank(i).cmp(&rank(j))));
    if rigid {
        order.truncate(RIGID_POOL);
    }
    let limit = if rigid { RIGID_DONORS } else { DONORS };
    let mut chosen = Vec::new();
    let mut keep = rows.clone();
    let mut scatter = 0.0;
    while !order.is_empty() && chosen.len() < limit {
        let mut best = None;
        for &track in &order {
            // Variation is nonnegative. Later candidates have larger (score, index).
            if best.as_ref().is_some_and(|&(score, index, _, _)| {
                scores[track] > score || (scores[track] == score && rank(track) >= rank(index))
            }) {
                break;
            }
            let joint = keep.overlap(&relations.visible[track]);
            if joint.len() < JOINT_ROWS {
                continue;
            }
            let mut variation: f64 = 0.0;
            if rigid && !chosen.is_empty() {
                let sample = joint.spaced(RANK_ROWS);
                for &peer in &chosen {
                    let radii: Vec<_> = sample
                        .iter()
                        .map(|&row| norm(sub(p.at(row, track), p.at(row, peer))))
                        .collect();
                    let centre = median(radii.clone());
                    let spread = median(radii.into_iter().map(|r| (r - centre).abs()).collect());
                    variation = variation.max(spread);
                }
            }
            let score = scores[track] + variation;
            if best.as_ref().is_none_or(|&(best_rank, best_track, _, _)| {
                score < best_rank || (score == best_rank && rank(track) < rank(best_track))
            }) {
                best = Some((score, track, joint, variation));
            }
            if !rigid {
                break;
            }
        }
        let Some((_, track, joint, variation)) = best else {
            break;
        };
        if rigid && chosen.len() >= 3 && variation > NOISE.max(2.0 * scatter) {
            break;
        }
        chosen.push(track);
        order.retain(|&j| j != track);
        keep = joint;
        scatter = scatter.max(variation);
    }
    if chosen.is_empty() {
        chosen.extend(order.first().copied());
    }
    chosen
}

fn indirect(
    p: &Packet,
    relations: &Relations<'_>,
    target: usize,
    rows: &Rows,
    available: &[bool],
) -> Option<(usize, Point, f64)> {
    let mut visited = vec![false; p.tracks()];
    visited[target] = true;
    let mut queue = std::collections::VecDeque::from([(target, [0.0; 3], 0.0)]);
    while let Some((node, offset, spread)) = queue.pop_front() {
        let known = if node == target {
            rows
        } else {
            &relations.visible[node]
        };
        for track in relations.columns() {
            if visited[track] {
                continue;
            }
            let shared = known.overlap(&relations.visible[track]);
            if shared.is_empty() {
                continue;
            }
            let differences: Vec<_> = shared.spaced(CAL_ROWS)
                .into_iter()
                .map(|row| sub(p.at(row, node), p.at(row, track)))
                .collect();
            let shift = median_point(&differences);
            let scatter = median(differences.iter().map(|&v| norm(sub(v, shift))).collect());
            let single_sample = if differences.len() == 1 {
                norm(shift)
            } else {
                0.0
            };
            let bound = spread + NOISE.max(scatter).max(single_sample);
            let total = add(offset, shift);
            if available[track] {
                return Some((track, total, bound));
            }
            visited[track] = true;
            queue.push_back((track, total, bound));
        }
    }
    None
}

fn proposals(
    p: &Packet,
    relations: &Relations<'_>,
    target: usize,
    rows: &Rows,
    first: usize,
    masks: &[bool],
    trace: bool,
) -> Proposals {
    let masks = masks.chunks_exact(p.tracks());
    let mut out = Proposals {
        xyz: vec![[[MISSING; METHODS]; 2]; masks.len()],
        signatures: vec![Signature::Missing; masks.len()],
        hints: vec![f64::NAN; masks.len()],
        donors: Vec::new(),
    };
    if rows.is_empty() {
        return out;
    }

    let scores = relations.ranks(p, target, rows);
    let mut by_mask = BTreeMap::<&[bool], Vec<usize>>::new();
    for (i, mask) in masks.clone().enumerate() {
        by_mask.entry(mask).or_default().push(i);
    }
    // Preserve the mask traversal order, then share any identical donor fits.
    let mut groups: Vec<DonorGroup> = Vec::new();
    for (mask, outputs) in by_mask {
        let peers: Vec<_> = (0..p.tracks()).filter(|&i| mask[i]).collect();
        if peers.is_empty() {
            continue;
        }
        let rigid = choose(p, relations, rows, &peers, &scores, true);
        let fitted = choose(p, relations, rows, &peers, &scores, false);
        if fitted.is_empty() {
            if let Some((track, offset, bound)) = indirect(p, relations, target, rows, mask) {
                for &i in &outputs {
                    out.xyz[i] = [[add(p.at(first + i, track), offset); METHODS]; 2];
                    out.signatures[i] = Signature::Bridge(track);
                    out.hints[i] = bound;
                }
                if trace {
                    out.donors.push(DonorGroup {
                        outputs,
                        rigid: vec![track],
                        fitted: vec![track],
                    });
                }
            }
            continue;
        }
        if let Some(group) = groups
            .iter_mut()
            .find(|g| g.rigid == rigid && g.fitted == fitted)
        {
            group.outputs.extend(outputs);
        } else {
            groups.push(DonorGroup {
                outputs,
                rigid,
                fitted,
            });
        }
    }

    let calibration = Calibration {
        p,
        visible: relations.visible,
        target,
        rows,
        first,
        masks,
        fits: &relations.fits,
    };
    for (signature, group) in groups.into_iter().enumerate() {
        let query: Vec<_> = group.outputs.iter().map(|&i| first + i).collect();
        let (rigid, rigid_hint) = calibration.evaluate(&query, &group.rigid, true);
        let (fits, fit_hint) = calibration.evaluate(&query, &group.fitted, false);
        let mut hint = NOISE.max(rigid_hint).max(fit_hint);
        if rows.len() == 1 {
            let row = rows.first().unwrap();
            let a = p.at(row, target).map(|x| x as f32);
            let b = p.at(row, group.fitted[0]).map(|x| x as f32);
            let [x, y, z] = std::array::from_fn(|i| a[i] - b[i]);
            hint = hint.max(f64::from((x * x + y * y + z * z).sqrt()));
        }
        for (n, &i) in group.outputs.iter().enumerate() {
            for join in 0..2 {
                out.xyz[i][join][0] = rigid[n][join][0];
                out.xyz[i][join][1..].copy_from_slice(&fits[n][join]);
            }
            out.signatures[i] = Signature::Joint(signature);
            out.hints[i] = hint;
        }
        if trace {
            out.donors.push(group);
        }
    }
    out
}

pub(super) fn rehearsals(rows: &Rows, a: usize, b: usize) -> Vec<(Range<usize>, Rows)> {
    if rows.len() < 2 || a == b {
        return Vec::new();
    }
    let left = rows.first().unwrap() < a;
    let right = rows.last().unwrap() >= b;
    let mut choices = Vec::new();
    let mut preceding = 0;
    for run in rows.runs() {
        let available = if left && right {
            run.len().saturating_sub(2)
        } else {
            run.len() / 2
        };
        let width = (b - a).min(available.max(1));
        let at = match (left, right) {
            (true, true) => (run.len() - width) / 2,
            (true, false) => run.len() - width,
            _ => 0,
        };
        let trial = run.start + at..run.start + at + width;
        let before = preceding + at;
        let keep = usize::from(left) * before + usize::from(right) * (rows.len() - before - width);
        if keep != 0 {
            choices.push((trial, keep));
        }
        preceding += run.len();
    }
    choices.sort_unstable_by_key(|(trial, keep)| {
        (
            std::cmp::Reverse(trial.len()),
            std::cmp::Reverse(*keep),
            trial.start,
        )
    });
    let minimum = choices
        .first()
        .map_or(1, |(first, _)| (first.len() / 2).max(1));
    choices
        .into_iter()
        .take(2)
        .filter(|(trial, _)| trial.len() >= minimum)
        .map(|(trial, _)| {
            let keep = rows.outside(left.then_some(trial.start), right.then_some(trial.end));
            (trial, keep)
        })
        .collect()
}

pub(super) fn handover(
    points: &[Point],
    signature: &[impl Eq],
    visible: &[usize],
    fps: f64,
) -> Vec<Point> {
    let cuts: Vec<_> = std::iter::once(0)
        .chain((1..signature.len()).filter(|&i| signature[i - 1] != signature[i]))
        .chain(std::iter::once(points.len()))
        .collect();
    let mut out = points.to_vec();
    if cuts.len() <= 2 {
        return out;
    }
    let mut shifts = vec![[None; 2]; cuts.len() - 1];
    for (k, cut) in cuts.windows(3).enumerate() {
        let [a, b, c] = [cut[0], cut[1], cut[2]];
        if !finite(points[b - 1]) || !finite(points[b]) {
            continue;
        }
        let nl = visible[b - 1].min(DONORS);
        let nr = visible[b].min(DONORS);
        let dl = &points[a.max((b - 1).saturating_sub(STEP_SAMPLES))..b];
        let dr = &points[b..c.min(b + 1 + STEP_SAMPLES)];
        let mut steps = Vec::new();
        for side in [
            (dl, nl >= nr || dr.len() == 1),
            (dr, nr >= nl || dl.len() == 1),
        ] {
            let (samples, include) = side;
            if samples.len() > 1 && include {
                let differences: Vec<_> = samples.windows(2).map(|w| sub(w[1], w[0])).collect();
                steps.push(median_point(&differences));
            }
        }
        let step = if steps.is_empty() {
            [0.0; 3]
        } else {
            evaluate::mean_point(&steps)
        };
        let jump = sub(sub(points[b], points[b - 1]), step);
        let share = (nr * nr) as f64 / (nl * nl + nr * nr) as f64;
        shifts[k][1] = Some(scale(jump, share));
        shifts[k + 1][0] = Some(scale(jump, -(1.0 - share)));
    }
    for (k, cut) in cuts.windows(2).enumerate() {
        let span = &mut out[cut[0]..cut[1]];
        if span.len() == 1 {
            let edges: Vec<_> = shifts[k].into_iter().flatten().collect();
            if !edges.is_empty() {
                span[0] = add(span[0], evaluate::mean_point(&edges));
            }
            continue;
        }
        let intervals = (span.len() - 1) as f64;
        for (i, point) in span.iter_mut().enumerate() {
            let u = i as f64 / intervals;
            for (shift, x) in [(shifts[k][0], u), (shifts[k][1], 1.0 - u)] {
                if let Some(shift) = shift {
                    let weight = (1.0 - x) * (-x * intervals / (HANDOVER_SECONDS * fps)).exp();
                    *point = add(*point, scale(shift, weight));
                }
            }
        }
    }
    out
}

struct Trial {
    truth: Vec<Point>,
    candidates: Proposals,
    counts: Vec<usize>,
}

fn estimate(
    p: &Packet, relations: &Relations<'_>, gap: Gap, trace: bool,
    components: Option<&mut [Vec<Point>; METHODS]>,
) -> (Prediction, Vec<Vec<usize>>) {
    let mut result = Prediction::empty(gap.len());
    if gap.len() == 0 {
        return (result, Vec::new());
    }
    let observed = &relations.visible[gap.track];
    let width = p.tracks();
    let masks: Vec<_> = (gap.first..gap.stop)
        .flat_map(|frame| (0..width).map(move |j| j != gap.track && finite(p.at(frame, j))))
        .collect();
    let main = proposals(p, relations, gap.track, observed, gap.first, &masks, trace);
    let mut fallback = Average::default();
    for &hint in &main.hints {
        fallback.add(hint);
    }
    let mut residuals = [[Average::default(); METHODS]; 2];
    let mut trials = Vec::new();
    for (test, training) in rehearsals(observed, gap.first, gap.stop) {
        let valid: Vec<_> = test
            .clone()
            .enumerate()
            .flat_map(|(i, frame)| {
                let start = (i * gap.len() / test.len()) * width;
                masks[start..start + width].iter().enumerate()
                    .map(move |(j, &visible)| visible && finite(p.at(frame, j)))
            })
            .collect();
        let candidates = proposals(p, relations, gap.track, &training, test.start, &valid, false);
        let truth: Vec<_> = test.clone().map(|row| p.at(row, gap.track)).collect();
        for (&target, row) in truth.iter().zip(&candidates.xyz) {
            for (join, errors) in residuals.iter_mut().enumerate() {
                for (method, errors) in errors.iter_mut().enumerate() {
                    errors.add(norm(sub(row[join][method], target)));
                }
            }
        }
        let counts = valid
            .chunks_exact(width)
            .map(|row| row.iter().filter(|&&v| v).count())
            .collect();
        trials.push(Trial {
            truth,
            candidates,
            counts,
        });
        result.rehearsal_frames = result.rehearsal_frames.max(test.len());
    }
    let fade = ((gap.len() as f64 / p.fps - SHORT_SECONDS) / (FULL_TAPER_SECONDS - SHORT_SECONDS))
        .clamp(0.0, 1.0);
    let scores: [f64; METHODS] = std::array::from_fn(|i| {
        let a = residuals[0][i].or(fallback.mean());
        let b = residuals[1][i].or(fallback.mean());
        (1.0 - fade) * a + fade * b
    });
    let mut long = scores.map(|x| {
        if x.is_nan() {
            x
        } else {
            x.max(BLEND_FLOOR).powi(-2)
        }
    });
    if long.iter().all(|x| x.is_finite()) {
        let sum: f64 = long.iter().sum();
        long.iter_mut().for_each(|x| *x /= sum);
    } else {
        long = SHORT_WEIGHTS;
    }
    let weights: [f64; METHODS] =
        std::array::from_fn(|i| (1.0 - fade) * SHORT_WEIGHTS[i] + fade * long[i]);
    let combined = |raw: &Proposals, counts: &[usize]| {
        let points: Vec<_> = raw
            .xyz
            .iter()
            .map(|row| {
                (0..METHODS).fold([0.0; 3], |point, i| {
                    let joined = add(scale(row[0][i], 1.0 - fade), scale(row[1][i], fade));
                    add(point, scale(joined, weights[i]))
                })
            })
            .collect();
        handover(&points, &raw.signatures, counts, p.fps)
    };
    let counts: Vec<_> = masks.chunks_exact(width).zip(gap.first..gap.stop)
        .map(|(mask, frame)| mask.iter().filter(|&&v| v).count() + usize::from(finite(p.at(frame, gap.track))))
        .collect();
    if let Some(components) = components {
        for (method, output) in components.iter_mut().enumerate() {
            let points: Vec<_> = main.xyz.iter().map(|row| {
                if fade == 0.0 { row[0][method] } else if fade == 1.0 { row[1][method] } else {
                    add(scale(row[0][method], 1.0 - fade), scale(row[1][method], fade))
                }
            }).collect();
            *output = handover(&points, &main.signatures, &counts, p.fps)
                .into_iter().map(|p| p.map(|x| x as f32 as f64)).collect();
        }
    }
    let mut points = combined(&main, &counts);
    let mut measured = Average::default();
    for trial in trials {
        for (point, target) in combined(&trial.candidates, &trial.counts)
            .into_iter()
            .zip(trial.truth)
        {
            measured.add(norm(sub(point, target)));
        }
    }
    let weighted = weights.iter().zip(scores).map(|(w, v)| w * v).sum();
    let error = measured.or(weighted);
    if error.is_finite() && points.iter().any(|p| p.iter().any(|x| x.is_finite())) {
        result.error = Some(error);
    }
    points.iter_mut().for_each(|point| *point = point.map(|x| f64::from(x as f32)));
    result.xyz = points;

    let mut donors = Vec::new();
    if trace {
        donors.resize_with(gap.len(), Vec::new);
        for group in main.donors {
            let mut used = Vec::new();
            if weights[0] > 0.0 {
                used.extend(group.rigid);
            }
            if weights[1..].iter().any(|&w| w > 0.0) {
                used.extend(group.fitted);
            }
            used.sort_unstable();
            used.dedup();
            for i in group.outputs {
                donors[i].clone_from(&used);
            }
        }
    }
    (result, donors)
}

#[derive(Clone, Copy, Default)]
struct Average {
    sum: f64,
    count: usize,
}

impl Average {
    fn add(&mut self, value: f64) {
        if value.is_finite() {
            self.sum += value;
            self.count += 1;
        }
    }

    fn mean(&self) -> f64 {
        self.sum / self.count as f64
    }

    fn or(&self, fallback: f64) -> f64 {
        if self.count == 0 {
            fallback
        } else {
            self.mean()
        }
    }
}

pub(super) fn fill(packet: &Packet, relations: &Relations<'_>, gap: Gap) -> Prediction {
    estimate(packet, relations, gap, false, None).0
}

pub(super) fn bank(
    packet: &Packet, relations: &Relations<'_>, gap: Gap,
) -> (Prediction, [Vec<Point>; METHODS]) {
    let mut components = std::array::from_fn(|_| Vec::new());
    let prediction = estimate(packet, relations, gap, false, Some(&mut components)).0;
    (prediction, components)
}

/// Report participating marker identities from the final weights, without
/// feeding the measurements back into placement.
#[cfg(test)]
pub(super) fn fill_traced(packet: &Packet, gap: Gap) -> (Prediction, Vec<Vec<usize>>) {
    estimate(packet, &Relations::new(&super::rows::visibility(packet)), gap, true, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::pattern::Kind;

    #[test]
    fn median_matches_total_order_with_ties_and_missing_values() {
        for values in [vec![], vec![f64::NAN], vec![4.0], vec![3.0, -2.0],
                       vec![2.0, 0.0, -0.0, 0.0, -2.0], vec![3.0, 1.0, 2.0, 2.0]] {
            let mut sorted = values.clone();
            sorted.sort_unstable_by(f64::total_cmp);
            let n = sorted.len();
            if n == 0 || values.iter().any(|v| v.is_nan()) {
                assert!(median(values).is_nan());
            } else {
                let want = if n % 2 == 0 { (sorted[n / 2 - 1] + sorted[n / 2]) * 0.5 } else { sorted[n / 2] };
                assert_eq!(median(values).to_bits(), want.to_bits());
            }
        }
    }

    #[test]
    fn rigid_search_keeps_later_stable_donors_and_breaks_ties_by_index() {
        let rows: Vec<_> = (0..80).collect();
        let packet = Packet {
            points: Arc::new(rows.iter().flat_map(|&r| [
                [0.0; 3], [0.1; 3], [0.1 + r as f64 * 0.01, 0.1, 0.1],
                [0.15, 0.1, 0.1], [0.1, 0.15, 0.1],
            ]).collect()),
            frames: rows.len(), kinds: vec![Kind::Additional; 5], fps: 100.0,
            gaps: vec![], selected: vec![0],
        };
        let visible = super::super::rows::visibility(&packet);
        let relations = Relations::new(&visible);
        assert_eq!(choose(&packet, &relations, &visible[0], &[4, 3, 2, 1], &[0.0, 0.0, 0.001, 0.002, 0.002], true), [1, 3, 4]);
        let ordered = relations.with_uid_order(&[0, 1, 2, 4, 3]);
        assert_eq!(choose(&packet, &ordered, &visible[0], &[4, 3, 2, 1], &[0.0, 0.0, 0.001, 0.002, 0.002], true), [1, 4, 3]);
    }

    #[test]
    fn donor_trace_reports_bridged_support_and_leaves_the_fit_unchanged() {
        let gap = Gap {
            track: 0,
            first: 2,
            stop: 6,
        };
        let points: Vec<_> = (0..8)
            .flat_map(|frame| {
                let x = frame as f64 * 0.125;
                [
                    if (2..6).contains(&frame) {
                        MISSING
                    } else {
                        [x + 0.25, 1.0, 2.0]
                    },
                    if matches!(frame, 4 | 5) {
                        MISSING
                    } else {
                        [x, 1.0, 2.0]
                    },
                    if (2..5).contains(&frame) {
                        [x - 0.5, 1.0, 2.0]
                    } else {
                        MISSING
                    },
                ]
            })
            .collect();
        let before: Vec<_> = points.iter().map(|p| p.map(f64::to_bits)).collect();
        let packet = Packet {
            points: points.into(),
            frames: 8,
            kinds: vec![Kind::Additional; 3],
            fps: 100.0,
            gaps: vec![gap],
            selected: vec![0],
        };
        let untraced = fill(&packet, &Relations::new(&super::super::rows::visibility(&packet)), gap);
        let (traced, donors) = fill_traced(&packet, gap);
        assert_eq!(
            traced.xyz[..3],
            [[0.5, 1.0, 2.0], [0.625, 1.0, 2.0], [0.75, 1.0, 2.0]]
        );
        assert!(traced.xyz[3].iter().all(|x| x.is_nan()));
        assert_eq!(donors, [vec![1], vec![1], vec![2], vec![]]);
        assert_eq!(untraced.error, traced.error);
        for (plain, logged) in untraced.xyz.into_iter().zip(traced.xyz) {
            assert_eq!(plain.map(f64::to_bits), logged.map(f64::to_bits));
        }
        for (&current, original) in packet.points.iter().zip(before) {
            assert_eq!(current.map(f64::to_bits), original);
        }
    }
}
