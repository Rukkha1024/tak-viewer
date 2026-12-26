//! Frozen F2B position geometry on the F2C structural set projection.
use super::math::{add, center_residual, det, dot, eye, matmul, mean_with_count, norm, scale, sub, svd3, transpose};
use super::{finite, measured, Gap, Mat3, Packet, Point, Prediction, Profile, MISSING};

mod calibration;
mod fallback;
mod joints;
mod motion;

pub(super) const DIRECT: u8 = 0;
pub(super) const LINKED: u8 = 1;
const PARTIAL: u8 = 2;
const BORROWED: u8 = 3;
const OFFSET: u8 = 4;
const EMPTY: u8 = 5;
const PAIR_ROWS: usize = 18;

// All rotations use the reference's row-vector convention.
fn rotate(v: Point, r: Mat3) -> Point {
    transpose(r).map(|col| dot(v, col))
}

fn proper(covariance: Mat3) -> (Mat3, Point) {
    let (mut u, s, vt) = svd3(covariance);
    let handedness = if det(matmul(u, vt)) < 0.0 { -1.0 } else { 1.0 };
    for row in &mut u {
        row[2] *= handedness;
    }
    (matmul(u, vt), s)
}

fn linspace_indices(length: usize, count: usize) -> Vec<usize> {
    if count <= 1 {
        return vec![0; count];
    }
    // NumPy multiplies each index by the floating-point step, floors it, and
    // sets the last element exactly. This also covers repeated rehearsal masks.
    let step = (length - 1) as f64 / (count - 1) as f64;
    let mut out: Vec<_> = (0..count).map(|i| (step * i as f64) as usize).collect();
    out[count - 1] = length - 1;
    out
}

fn spaced(indices: Vec<usize>, limit: usize) -> Vec<usize> {
    if indices.len() <= limit {
        return indices;
    }
    linspace_indices(indices.len(), limit)
        .iter()
        .map(|&i| indices[i])
        .collect()
}

fn around(rows: &[usize], frame: usize) -> usize {
    let after = rows.partition_point(|&r| r < frame).min(rows.len() - 1);
    let before = after.saturating_sub(1);
    if rows[before].abs_diff(frame) <= rows[after].abs_diff(frame) {
        before
    } else {
        after
    }
}

fn quantile_sorted(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let index = q * (sorted.len() - 1) as f64;
    let lo = sorted[index.floor() as usize];
    let hi = sorted[index.ceil() as usize];
    lo + (hi - lo) * index.fract()
}

pub(super) fn quantile(mut values: Vec<f64>, q: f64) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    quantile_sorted(&values, q)
}

pub(super) fn center(points: &[Point]) -> Point {
    std::array::from_fn(|c| quantile(points.iter().map(|p| p[c]).collect(), 0.5))
}

#[cfg(test)]
#[test]
fn full_column_projection_follows_the_requested_order() {
    let points = vec![[1.0; 3], [2.0; 3], [3.0; 3], [4.0; 3]];
    let packet = Packet {
        points: points.into(), frames: 2, kinds: vec![super::Kind::Set; 2],
        fps: 100.0, gaps: vec![], selected: vec![],
    };
    let set = SetPoints::new(&packet, &[1, 0]);
    let rows = Frames::from_packet(&set, vec![0, 1]);
    assert_eq!(rows.points, vec![[2.0; 3], [1.0; 3], [4.0; 3], [3.0; 3]]);
}

pub(super) struct SetPoints<'a> {
    packet: &'a Packet,
    columns: &'a [usize],
    frames: usize,
    fps: f64,
}

impl<'a> SetPoints<'a> {
    pub(super) fn new(packet: &'a Packet, columns: &'a [usize]) -> Self {
        Self { packet, columns, frames: packet.frames, fps: packet.fps }
    }

    fn tracks(&self) -> usize {
        self.columns.len()
    }

    fn at(&self, frame: usize, track: usize) -> Point {
        self.packet.at(frame, self.columns[track])
    }
}

struct Frames {
    rows: Vec<usize>,
    points: Vec<Point>,
    tracks: usize,
}

impl Frames {
    fn from_packet(packet: &SetPoints<'_>, rows: Vec<usize>) -> Self {
        Self::with_points(packet, rows, Vec::new())
    }

    fn with_points(packet: &SetPoints<'_>, rows: Vec<usize>, mut points: Vec<Point>) -> Self {
        let tracks = packet.tracks();
        points.clear();
        points.reserve_exact(rows.len() * tracks);
        if packet.columns.iter().copied().eq(0..packet.packet.tracks()) {
            for &row in &rows {
                points.extend_from_slice(&packet.packet.points[row * tracks..(row + 1) * tracks]);
            }
        } else {
            for &row in &rows {
                points.extend(packet.columns.iter().map(|&track| packet.packet.at(row, track)));
            }
        }
        Self {
            rows,
            points,
            tracks,
        }
    }

    fn row(&self, index: usize) -> &[Point] {
        &self.points[index * self.tracks..(index + 1) * self.tracks]
    }

    fn at(&self, index: usize, track: usize) -> Point {
        self.points[index * self.tracks + track]
    }

    fn window(&self, range: std::ops::Range<usize>) -> FrameWindow<'_> {
        FrameWindow {
            points: &self.points[range.start * self.tracks..range.end * self.tracks],
            rows: &self.rows[range],
            tracks: self.tracks,
        }
    }
}

struct FrameWindow<'a> {
    rows: &'a [usize],
    points: &'a [Point],
    tracks: usize,
}

impl FrameWindow<'_> {
    fn row(&self, index: usize) -> &[Point] {
        &self.points[index * self.tracks..(index + 1) * self.tracks]
    }

    fn at(&self, index: usize, track: usize) -> Point {
        self.points[index * self.tracks + track]
    }
}

struct Bone {
    ids: Vec<usize>,
    local: Vec<Point>,
    weights: Vec<f64>,
}

#[derive(Copy, Clone)]
struct Pose {
    rotation: Mat3,
    shift: Point,
    count: usize,
    direct: bool,
}

impl Pose {
    fn world(&self, local: Point) -> Point {
        add(rotate(local, self.rotation), self.shift)
    }
    fn local(&self, world: Point) -> Point {
        rotate(sub(world, self.shift), transpose(self.rotation))
    }
}

// Measured marker pairs and optional calibrated joint-centre constraints have
// exactly the same weight/centering semantics in the proper rigid fit.
fn rigid(
    bone: &Bone,
    points: &[Point],
    extras: &[(Point, Point, f64)],
    prior: Mat3,
    weight: f64,
) -> Pose {
    let pairs = || {
        bone.ids
            .iter()
            .enumerate()
            .map(|(i, &id)| (bone.local[i], points[id], bone.weights[i]))
            .chain(extras.iter().copied())
            .filter(|&(l, w, _)| finite(l) && finite(w))
    };
    let mut mass = 0.0f64;
    let (mut lc, mut wc) = ([0.0; 3], [0.0; 3]);
    for (l, w, k) in pairs() {
        mass += k;
        lc = add(lc, scale(l, k));
        wc = add(wc, scale(w, k));
    }
    let count = bone.ids.iter().filter(|&&id| finite(points[id])).count();
    lc = scale(lc, 1.0 / mass.max(1e-12));
    wc = scale(wc, 1.0 / mass.max(1e-12));
    let mut cov = prior.map(|row| scale(row, weight));
    for (l, w, k) in pairs() {
        let l = scale(sub(l, lc), k);
        let w = sub(w, wc);
        for i in 0..3 {
            for j in 0..3 {
                cov[i][j] += l[i] * w[j];
            }
        }
    }
    let (rotation, singular) = proper(cov);
    Pose {
        rotation,
        shift: sub(wc, rotate(lc, rotation)),
        count,
        direct: count >= 3 && singular[1] > 0.000012,
    }
}

fn fitted(bone: &Bone, frames: &Frames) -> Vec<Pose> {
    (0..frames.rows.len())
        .map(|i| rigid(bone, frames.row(i), &[], eye(), 1e-9))
        .collect()
}

pub(super) struct Model {
    calibration: Frames,
    bones: Vec<Bone>,
    owners: Vec<Option<usize>>,
    poses: Vec<Vec<Pose>>,
    distance: Vec<Vec<f64>>,
    edges: Vec<Vec<motion::Edge>>,
    trials: Vec<usize>,
    offsets: Option<fallback::OffsetTable>,
    query_motion: Option<QueryMotion>,
}

struct QueryMotion {
    by_frame: Vec<u32>,
    states: Vec<Vec<motion::State>>,
}

impl QueryMotion {
    fn prepare(packet: &SetPoints<'_>, model: &Model) -> Option<Self> {
        const MAX_BYTES: usize = 64 * 1024 * 1024;
        if !super::extended(packet.frames, packet.fps) || model.bones.is_empty() {
            return None;
        }
        let rows: Vec<_> = (0..packet.frames).filter(|&row| {
            (0..packet.tracks()).any(|track| !finite(packet.at(row, track)))
        }).collect();
        let per_row = std::mem::size_of::<Vec<motion::State>>()
            + model.bones.len() * std::mem::size_of::<motion::State>();
        if rows.is_empty() || rows.len() * per_row + packet.frames * std::mem::size_of::<u32>() > MAX_BYTES {
            return None;
        }
        let mut by_frame = vec![u32::MAX; packet.frames];
        for (i, &frame) in rows.iter().enumerate() {
            by_frame[frame] = i as u32;
        }
        // Bound transient observation copies during preparation.
        let mut states = Vec::with_capacity(rows.len());
        for rows in rows.chunks(2048) {
            let part = Frames::from_packet(packet, rows.to_vec());
            states.extend(motion::solve(model, &part, packet.fps, super::action_width().min(4)));
        }
        Some(Self { by_frame, states })
    }

    fn get<'a>(&'a self, rows: &[usize]) -> Option<Vec<&'a [motion::State]>> {
        rows.iter().map(|&frame| self.states.get(self.by_frame[frame] as usize)
            .map(Vec::as_slice)).collect()
    }
}

fn min_distance(distance: &[f64], bone: &Bone) -> f64 {
    bone.ids
        .iter()
        .map(|&id| distance[id])
        .fold(f64::INFINITY, f64::min)
}

#[derive(Copy, Clone)]
struct Placement {
    value: Point,
    mode: u8,
}

fn place(
    model: &Model,
    query: &FrameWindow<'_>,
    solved: &[&[motion::State]],
    track: usize,
    fps: f64,
) -> Vec<Placement> {
    let mut out = vec![
        Placement {
            value: MISSING,
            mode: EMPTY
        };
        query.rows.len()
    ];
    if let Some(owner) = model.owners[track] {
        let bone = &model.bones[owner];
        let local = bone.local[bone.ids.iter().position(|&i| i == track).unwrap()];
        for (placement, states) in out.iter_mut().zip(solved) {
            let state = &states[owner];
            if state.depth < 100 {
                placement.value = state.pose.world(local);
                placement.mode = if state.pose.direct {
                    DIRECT
                } else if state.depth != 20 {
                    LINKED
                } else {
                    PARTIAL
                };
            }
        }
    }
    if out.iter().any(|o| o.mode == EMPTY) {
        fallback::complete(model, query, solved, track, fps, &mut out);
    }
    out
}

fn join(packet: &SetPoints<'_>, gap: Gap, raw: &[Placement]) -> Vec<Point> {
    let mut out: Vec<_> = raw.iter().map(|p| p.value).collect();
    let n = out.len();
    let two = gap.first > 0
        && gap.stop < packet.frames
        && finite(packet.at(gap.first - 1, gap.track))
        && finite(packet.at(gap.stop, gap.track));
    for left in [true, false] {
        let Some(edge) = (if left {
            gap.first.checked_sub(1)
        } else {
            Some(gap.stop)
        }) else {
            continue;
        };
        if edge >= packet.frames {
            continue;
        }
        let edge_point = packet.at(edge, gap.track);
        let index = |k: usize| if left { k } else { n - 1 - k };
        let first = raw[index(0)].value;
        if !finite(edge_point) || !finite(first) {
            continue;
        }
        let side = if left {
            gap.first.saturating_sub(5)..gap.first
        } else {
            gap.stop..(gap.stop + 5).min(packet.frames)
        };
        let steps: Vec<_> = (side.start + 1..side.end)
            .filter_map(|f| {
                let delta = sub(packet.at(f, gap.track), packet.at(f - 1, gap.track));
                finite(delta).then(|| if left { delta } else { scale(delta, -1.0) })
            })
            .collect();
        let step = if !steps.is_empty() {
            center(&steps)
        } else if n >= 2 && finite(raw[index(1)].value) {
            sub(raw[index(1)].value, first)
        } else {
            [0.0; 3]
        };
        let offset = sub(add(edge_point, step), first);
        let scale_frames = (packet.fps * 0.12).max(2.0);
        for k in 0..n {
            let mut weight = (-(k as f64 / scale_frames).powi(2)).exp();
            if two {
                weight *= if n == 1 {
                    0.5
                } else {
                    1.0 - k as f64 / (n - 1) as f64
                };
            }
            out[index(k)] = add(out[index(k)], scale(offset, weight));
        }
    }
    out
}

#[derive(Default)]
struct Rehearsal {
    losses: [Vec<f64>; 6],
}

fn rehearse(model: &Model, packet: &SetPoints<'_>, query: &Frames, tracks: &[usize], width: usize) -> Vec<Rehearsal> {
    let mut errors: Vec<_> = (0..packet.tracks()).map(|_| Rehearsal::default()).collect();
    let observed = |row: usize| {
        tracks
            .iter()
            .filter(|&&t| finite(packet.at(row, t)))
            .count()
    };
    let most = model.trials.iter().map(|&r| observed(r)).max().unwrap_or(0);
    if most == 0 {
        return errors;
    }
    let truth = spaced(
        model
            .trials
            .iter()
            .copied()
            .filter(|&r| observed(r) == most)
            .collect(),
        40,
    );
    let sample = spaced((0..query.rows.len()).collect(), 40);
    let masks: Vec<_> = linspace_indices(sample.len(), truth.len())
        .into_iter()
        .map(|i| sample[i])
        .collect();
    let mut held = Frames::from_packet(packet, truth);
    for (i, &m) in masks.iter().enumerate() {
        for (k, &p) in query.row(m).iter().enumerate() {
            if !finite(p) {
                held.points[i * held.tracks + k] = MISSING;
            }
        }
    }
    let poses = motion::solve(model, &held, packet.fps, width);
    let poses: Vec<_> = poses.iter().map(Vec::as_slice).collect();
    for &track in tracks {
        let placed = place(model, &held.window(0..held.rows.len()), &poses, track, packet.fps);
        for (i, p) in placed.iter().enumerate() {
            if !finite(query.at(masks[i], track)) {
                let loss = norm(sub(p.value, packet.at(held.rows[i], track)));
                if loss.is_finite() {
                    errors[track].losses[p.mode as usize].push(loss);
                }
            }
        }
    }
    errors
}

pub(super) fn learn(packet: &SetPoints<'_>, prepare_offsets: bool) -> Model {
    let mut model = calibration::learn(packet);
    if prepare_offsets {
        model.offsets = Some(fallback::OffsetTable::new(&model.calibration));
        model.query_motion = QueryMotion::prepare(packet, &model);
    }
    model
}

pub(super) fn fill(
    packet: &SetPoints<'_>, model: &Model, gaps: &[Gap], width: usize, mut profile: Option<&mut Profile>,
    workspace: &std::sync::Mutex<Vec<Point>>,
) -> Vec<Prediction> {
    if gaps.is_empty() {
        return Vec::new();
    }
    let mut spans: Vec<_> = gaps.iter().map(|g| (g.first, g.stop)).collect();
    spans.sort_unstable();
    let mut frames = Vec::new();
    let mut end = 0;
    for (first, stop) in spans {
        frames.extend(first.max(end)..stop);
        end = end.max(stop);
    }
    let mut tracks: Vec<_> = gaps.iter().map(|g| g.track).collect();
    tracks.sort_unstable();
    tracks.dedup();
    let mut result: Vec<_> = gaps.iter().map(|g| Prediction::empty(g.len())).collect();
    if frames.is_empty() {
        return result;
    }
    let cells = frames.len() * packet.tracks();
    let mut reusable = workspace.try_lock().ok().filter(|buffer| buffer.capacity() >= cells);
    let points = reusable.as_deref_mut().map(std::mem::take).unwrap_or_default();
    let query = Frames::with_points(packet, frames, points);
    let on_demand;
    let cached = measured(profile.as_deref_mut().map(|p| &mut p.set_query), || {
        model.query_motion.as_ref().and_then(|cache| cache.get(&query.rows))
    });
    let poses = if let Some(cached) = cached {
        cached
    } else {
        on_demand = measured(profile.as_deref_mut().map(|p| &mut p.set_query), || {
            motion::solve(model, &query, packet.fps, width)
        });
        on_demand.iter().map(Vec::as_slice).collect()
    };
    let errors = measured(profile.as_deref_mut().map(|p| &mut p.set_rehearsal), || {
        rehearse(model, packet, &query, &tracks, width)
    });
    let placed = measured(profile.map(|p| &mut p.set_placement), || {
        // Donor and bone ordering use calibration. A donor discarded here cannot
        // place a point inside this gap, even if it could elsewhere in the union.
        crate::par::par_map_at_most(gaps, width, |&gap| {
            let first = query.rows.partition_point(|&r| r < gap.first);
            let window = first..first + gap.len();
            place(model, &query.window(window.clone()), &poses[window], gap.track, packet.fps)
        })
    });
    for ((&gap, raw), prediction) in gaps.iter().zip(placed).zip(&mut result) {
        if raw.is_empty() {
            continue;
        }
        let losses = &errors[gap.track].losses;
        let mut quality = [0.006, 0.026, 0.038, 0.030, 0.065, f64::NAN];
        for (state, measured) in losses.iter().enumerate() {
            if measured.len() >= 3 {
                quality[state] = (measured.iter().sum::<f64>() / measured.len() as f64).max(0.0002);
            }
        }
        prediction.xyz = join(packet, gap, &raw)
            .into_iter()
            .map(|point| point.map(|v| f64::from(v as f32)))
            .collect();
        prediction.mode = raw.iter().map(|r| r.mode).collect();
        prediction.confidence = raw.iter().map(|r| quality[r.mode as usize]).collect();
        let n = prediction.confidence.iter().filter(|v| v.is_finite()).count();
        prediction.error = (n > 0).then(|| {
            prediction.confidence.iter().copied().filter(|v| v.is_finite()).sum::<f64>() / n as f64
        });
        prediction.rehearsal_frames = losses.iter().map(Vec::len).sum();
    }
    if let Some(mut reusable) = reusable {
        *reusable = query.points;
    }
    result
}
