//! Frozen N11 distance test. Only observed coordinates calibrate donor limits.
use super::{quantile, Metadata};
use crate::edit::pattern::{
    finite,
    math::{norm, sub},
    rows::Rows,
    Packet, Point,
};

pub(super) fn predict(
    p: &Packet,
    metadata: &Metadata<'_>,
    rows: &[Rows],
    routed: &[Point],
    viewer: &[Point],
) -> Vec<Point> {
    let mut result = routed.to_vec();
    let mut offset = 0;
    for &gap in &p.gaps {
        let start = offset;
        offset += gap.len();
        let base = &routed[start..offset];
        let challenger = &viewer[start..offset];
        if rows[gap.track].len() < 16
            || !base
                .iter()
                .zip(challenger)
                .any(|(&a, &b)| norm(sub(a, b)) * 1000.0 > 5.0)
        {
            continue;
        }
        let calibration = rows[gap.track].linspace(128);
        let required = 16.max((calibration.len() * 3).div_ceil(4));
        let mut limits = Vec::new();
        for donor in 0..p.tracks() {
            if donor == gap.track || !rows[donor].intersects(gap.first..gap.stop) {
                continue;
            }
            let mut distances: Vec<_> = calibration
                .iter()
                .filter_map(|&frame| {
                    let other = p.at(frame, donor);
                    finite(other).then(|| norm(sub(other, p.at(frame, gap.track))) * 1000.0)
                })
                .collect();
            if distances.len() >= required {
                let low = quantile(&mut distances, 0.05);
                let high = quantile(&mut distances, 0.95);
                limits.push((donor, low, high));
            }
        }
        limits.sort_by(|&(a, lo_a, hi_a), &(b, lo_b, hi_b)| {
            (hi_a - lo_a)
                .total_cmp(&(hi_b - lo_b))
                .then(metadata.uids[a].cmp(&metadata.uids[b]))
        });
        limits.truncate(4);
        let (separation, excess) = if gap.len() as f64 / p.fps > 15.0 {
            (100.0, 4.0)
        } else {
            (50.0, 5.0)
        };
        for (i, (&a, &b)) in base.iter().zip(challenger).enumerate() {
            if !finite(a) || !finite(b) || norm(sub(a, b)) * 1000.0 <= separation {
                continue;
            }
            let mut support = 0;
            let (mut old, mut new) = (0.0_f64, 0.0_f64);
            for &(track, lo, hi) in &limits {
                let donor = p.at(gap.first + i, track);
                if finite(donor) {
                    let score = |point| {
                        let distance = norm(sub(point, donor)) * 1000.0;
                        0.0_f64.max(lo - distance).max(distance - hi)
                    };
                    support += 1;
                    old = old.max(score(a));
                    new = new.max(score(b));
                }
            }
            if support >= 2 && old - new > separation && new <= excess {
                result[start + i] = b;
            }
        }
    }
    result
}
