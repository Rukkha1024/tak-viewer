//! Display-only eight-marker centre of mass.

use std::ops::Range;

use crate::geom::vec3d::{add, dot_sum, finite, scale as mul, sub};
use crate::tak::{uid_hex, Take, Uid};

use super::direction::{self, Facing, Horizontal};
use super::model::point_clock;
use super::profile::{self, Selection};
use super::roles::{BoundRoles, Role, Role::*};

type Point = [f64; 3];
const MISSING: Point = [f64::NAN; 3];
const TRACKING_COUNT: usize = 24;
// The tracking-role order in the reference port, ordered by Full Body 39 slot.
const TRACKING: [Role; TRACKING_COUNT] = [
    LASI, RASI, LPSI, RPSI, C7, T10, CLAV, STRN, LFHD, RFHD, LBHD, RBHD, LTHI, LKNE, LANK, LTIB,
    LTOE, LHEE, RTHI, RKNE, RANK, RTIB, RTOE, RHEE,
];
const WEIGHTS: [(usize, f64, BodyPart); 8] = [
    (0, 0.125, BodyPart::Pelvis),
    (1, 0.125, BodyPart::Pelvis),
    (4, 0.240, BodyPart::Trunk),
    (6, 0.240, BodyPart::Trunk),
    (13, 0.070, BodyPart::Knee),
    (14, 0.065, BodyPart::Ankle),
    (19, 0.070, BodyPart::Knee),
    (20, 0.065, BodyPart::Ankle),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BodyPart {
    Trunk,
    Pelvis,
    Knee,
    Ankle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    NoSkeleton,
    MultipleSkeletons,
    NoTrunk,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DisplayFrame {
    Position([f32; 3]),
    Missing(BodyPart),
}

pub struct DisplaySeries {
    pub first_frame: i64,
    pub frames: Vec<DisplayFrame>,
    /// The file axis the person's front-back line follows, for the names of the graph's lanes.
    pub front_back: Option<Horizontal>,
    /// Where the person faces, frame by frame. Empty without `front_back`.
    pub facing: Vec<Facing>,
}

impl DisplaySeries {
    pub fn at(&self, frame: i64) -> Option<DisplayFrame> {
        let index = usize::try_from(frame.checked_sub(self.first_frame)?).ok()?;
        self.frames.get(index).copied()
    }
}

/// The viewer's scale maps stored coordinates into its display space. All gap positions belong
/// to the local scratch buffers and the result shares only COM, on the original frame clock.
pub fn display_series(
    take: &Take,
    selected: Option<Uid>,
    scale: f32,
    cancelled: &dyn Fn() -> bool,
) -> Option<Result<DisplaySeries, Unavailable>> {
    series_with_sources(take, selected, scale, cancelled, None)
}

/// Optional per-frame evidence for a headless export. No extra screen buffer.
pub(crate) struct Evidence {
    pub pelvis_recorded: bool,
    pub all_recorded: bool,
    pub centre_filled: bool,
}

pub(crate) fn series_with_sources(
    take: &Take,
    selected: Option<Uid>,
    scale: f32,
    cancelled: &dyn Fn() -> bool,
    sources: Option<&mut Vec<Evidence>>,
) -> Option<Result<DisplaySeries, Unavailable>> {
    let result = bind(take, selected, scale, cancelled);
    match result {
        Ok(Some(columns)) => {
            let frames = calculate(&columns, take.frame_rate, cancelled, sources)?;
            let front_back = direction::front_back(&columns[0], &columns[1]);
            Some(Ok(DisplaySeries {
                first_frame: take.start_frame,
                frames,
                front_back,
                facing: front_back.map_or(Vec::new(), |axis| direction::facing(&columns[0], &columns[1], axis)),
            }))
        }
        Ok(None) => None,
        Err(reason) => Some(Err(reason)),
    }
}

/// The Skeleton to ask for by UID. `None`: the only one there is.
pub(super) fn requested_skeleton(take: &Take, selected: Option<Uid>) -> Result<Option<String>, Unavailable> {
    match take.assets.len() {
        0 => Err(Unavailable::NoSkeleton),
        1 => Ok(None),
        _ => Ok(Some(uid_hex(&selected.ok_or(Unavailable::MultipleSkeletons)?))),
    }
}

fn bind(
    take: &Take,
    selected: Option<Uid>,
    unit_scale: f32,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<[Vec<Point>; TRACKING_COUNT]>, Unavailable> {
    if cancelled() {
        return Ok(None);
    }
    let requested = requested_skeleton(take, selected)?;
    let selection = profile::select(take, Selection::Walking(requested.as_deref()));
    let skeleton = selection.0.ok_or(Unavailable::NoSkeleton)?;
    if skeleton.profile.slot(C7).is_none() || skeleton.profile.slot(CLAV).is_none() {
        return Err(Unavailable::NoTrunk);
    }
    let (_, first, _, count) = point_clock(take).map_err(|_| Unavailable::NoSkeleton)?;
    let bindings = BoundRoles::new(take, &Default::default(), selection);
    let mut columns = std::array::from_fn(|_| Vec::new());
    for (index, column) in columns.iter_mut().enumerate() {
        if cancelled() {
            return Ok(None);
        }
        column
            .try_reserve_exact(count)
            .map_err(|_| Unavailable::NoSkeleton)?;
        column.resize(count, MISSING);
        if let Some(track) = bindings.get(TRACKING[index]).track() {
            for (&frame, point) in track.frames.iter().zip(track.xyz.iter()) {
                if let Some(sample) = frame
                    .checked_sub(first)
                    .and_then(|n| column.get_mut(n as usize))
                {
                    *sample = point.map(|value| f64::from(value) * f64::from(unit_scale));
                }
            }
        }
    }
    Ok(Some(columns))
}

fn gaps(column: &[Point]) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut end = 0;
    std::iter::from_fn(move || {
        let start = end + column[end..].iter().position(|&point| !finite(point))?;
        end = column[start..]
            .iter()
            .position(|&point| finite(point))
            .map_or(column.len(), |n| start + n);
        Some(start..end)
    })
}

fn mean(columns: &[Vec<Point>; TRACKING_COUNT], donors: &[usize], frame: usize) -> Point {
    mul(
        donors
            .iter()
            .fold([0.0; 3], |sum, &index| add(sum, columns[index][frame])),
        1.0 / donors.len() as f64,
    )
}

fn distance(a: Point, b: Point) -> f64 {
    let delta = sub(a, b);
    dot_sum(delta, delta).sqrt()
}

fn follow_marker(
    columns: &[Vec<Point>; TRACKING_COUNT],
    marker: usize,
    limit: usize,
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<Point>> {
    let observed = &columns[marker];
    let mut filled = observed.clone();
    let mut ranking = crate::geom::GapDonors::new(columns.len());
    for gap in gaps(observed) {
        if cancelled() {
            return None;
        }
        let Some((left, right, donors)) = ranking.select(
            columns,
            marker,
            &gap,
            limit,
            |column, span| column[span].iter().copied().all(finite),
            distance,
        ) else {
            continue;
        };
        let offset = sub(observed[left], mean(columns, donors, left));
        let drift = sub(sub(observed[right], mean(columns, donors, right)), offset);
        let span = (right - left) as f64;
        for frame in gap {
            let t = (frame - left) as f64 / span;
            filled[frame] = add(mean(columns, donors, frame), add(offset, mul(drift, t)));
        }
    }
    Some(filled)
}

fn slope(samples: &[Point]) -> Point {
    let count = samples.iter().filter(|&&point| finite(point)).count();
    if count < 2 {
        return [0.0; 3];
    }
    let mid = (count - 1) as f64 * 0.5;
    let (sum, denominator) = samples
        .iter()
        .copied()
        .filter(|&point| finite(point))
        .enumerate()
        .fold(([0.0; 3], 0.0), |(sum, denominator), (i, point)| {
            let t = i as f64 - mid;
            (add(sum, mul(point, t)), denominator + t * t)
        });
    mul(sum, denominator.recip())
}

/// Work through gaps in order as in the reference. An earlier cubic can contribute
/// to a later gap's five-frame slope. The returned series keeps only bounded inner fills.
fn curve(com: &[Point], cancelled: &dyn Fn() -> bool) -> Option<Vec<Point>> {
    let mut full = com.to_vec();
    for Range { start, end } in gaps(com) {
        if cancelled() {
            return None;
        }
        let left = start.checked_sub(1).map(|i| full[i]);
        let right = full.get(end).copied();
        let before = slope(&full[start.saturating_sub(5)..start]);
        let after = slope(&full[end..(end + 5).min(full.len())]);
        let span = (end - start + 1) as f64;
        for (i, point) in full[start..end].iter_mut().enumerate() {
            if i % 1024 == 0 && cancelled() {
                return None;
            }
            let step = (i + 1) as f64;
            *point = match (left, right) {
                (Some(a), Some(b)) => {
                    let t = step / span;
                    let t2 = t * t;
                    let t3 = t2 * t;
                    add(
                        add(
                            add(
                                mul(a, 2.0 * t3 - 3.0 * t2 + 1.0),
                                mul(before, (t3 - 2.0 * t2 + t) * span),
                            ),
                            mul(b, 3.0 * t2 - 2.0 * t3),
                        ),
                        mul(after, (t3 - t2) * span),
                    )
                }
                (Some(a), None) => add(a, mul(before, step)),
                (None, Some(b)) => sub(b, mul(after, span - step)),
                (None, None) => break,
            };
        }
    }
    Some(full)
}

fn calculate(
    columns: &[Vec<Point>; TRACKING_COUNT],
    rate: f64,
    cancelled: &dyn Fn() -> bool,
    mut sources: Option<&mut Vec<Evidence>>,
) -> Option<Vec<DisplayFrame>> {
    let marker_limit = (rate * 0.5) as usize;
    let blind_limit = (rate * 0.25) as usize;
    let mut filled = Vec::with_capacity(WEIGHTS.len());
    for (index, _, _) in WEIGHTS {
        filled.push(follow_marker(columns, index, marker_limit, cancelled)?);
    }
    let count = columns[0].len();
    let mut com = Vec::with_capacity(count);
    let mut result = Vec::with_capacity(count);
    if let Some(rows) = &mut sources {
        rows.clear();
        rows.reserve(count);
    }
    for frame in 0..count {
        if frame % 1024 == 0 && cancelled() {
            return None;
        }
        let mut sum = [0.0; 3];
        let mut missing = None;
        for ((_, weight, part), column) in WEIGHTS.into_iter().zip(&filled) {
            let point = column[frame];
            if finite(point) {
                sum = add(sum, mul(point, weight));
            } else {
                missing = Some(missing.map_or(part, |earlier: BodyPart| earlier.min(part)));
            }
        }
        if let Some(rows) = &mut sources {
            rows.push(Evidence {
                pelvis_recorded: finite(columns[0][frame]) && finite(columns[1][frame]),
                all_recorded: WEIGHTS.iter().all(|&(i, _, _)| finite(columns[i][frame])),
                centre_filled: false,
            });
        }
        com.push(if missing.is_some() { MISSING } else { sum });
        result.push(missing.map_or_else(
            || DisplayFrame::Position(sum.map(|v| v as f32)),
            DisplayFrame::Missing,
        ));
    }
    if gaps(&com).next().is_some() {
        let full = curve(&com, cancelled)?;
        for gap in gaps(&com) {
            if gap.start > 0 && gap.end < count && gap.len() <= blind_limit {
                for frame in gap {
                    if let Some(rows) = &mut sources {
                        rows[frame].centre_filled = true;
                    }
                    result[frame] = DisplayFrame::Position(full[frame].map(|value| value as f32));
                }
            }
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests;
