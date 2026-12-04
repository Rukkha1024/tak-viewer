// Frozen i2_router_sol recovery. The caller shares Astra's hash-canonical
// snapshot and its E1 proposal, both computed after erasing the whole action.
use super::math::{add, norm, scale, sub};
use super::{Gap, Packet, Point, Prediction, finite};

mod analogue;

#[derive(Clone, Copy)]
enum Duration {
    Short,
    Half,
    One,
    Long,
}

impl Duration {
    fn from_seconds(seconds: f64) -> Self {
        if seconds <= 0.125 {
            Self::Short
        } else if seconds <= 0.55 {
            Self::Half
        } else if seconds <= 1.05 {
            Self::One
        } else {
            Self::Long
        }
    }
}

#[derive(Clone, Copy)]
enum Geometry {
    Unseen,
    Sparse,
    Turnover,
    SteadyThree,
    SteadyOne,
    Variable,
}

enum Alternative {
    C1,
    Analogue,
}

fn route(duration: Duration, geometry: Geometry, edge: bool) -> Option<(Alternative, f64)> {
    use Alternative::{Analogue, C1};
    use Duration::{Half, One};
    use Geometry::{SteadyOne, SteadyThree, Variable};
    match (duration, geometry, edge) {
        (Half, SteadyOne, _) | (Half, SteadyThree, true) | (One, SteadyOne, true) => {
            Some((C1, 0.5))
        }
        (Half, SteadyThree, false) => Some((Analogue, 0.25)),
        (Half | One, Variable, false) | (One, SteadyOne, false) => Some((C1, 0.25)),
        _ => None,
    }
}

fn geometry(packet: &Packet, gap: Gap, recorded: &super::rows::Rows) -> Geometry {
    if recorded.is_empty() {
        return Geometry::Unseen;
    }
    let mut counts = vec![0; gap.len()];
    let mut continuous = 0;
    for track in 0..packet.tracks() {
        let mut visible = 0;
        for (row, count) in (gap.first..gap.stop).zip(&mut counts) {
            if finite(packet.at(row, track)) {
                *count += 1;
                visible += 1;
            }
        }
        continuous += usize::from(visible == gap.len());
    }
    if counts.iter().any(|&count| count <= 2) {
        return Geometry::Sparse;
    }
    if continuous < 3 {
        return Geometry::Turnover;
    }
    let sample = recorded.spaced(160);
    let mut stable = vec![0; gap.len()];
    for track in 0..packet.tracks() {
        if track == gap.track || !(gap.first..gap.stop).any(|row| finite(packet.at(row, track))) {
            continue;
        }
        let distances: Vec<_> = sample
            .iter()
            .filter_map(|&row| {
                let donor = packet.at(row, track);
                finite(donor).then(|| norm(sub(packet.at(row, gap.track), donor)))
            })
            .collect();
        if distances.len() < 20 {
            continue;
        }
        let centre = median(distances.clone());
        let variation = median(distances.into_iter().map(|v| (v - centre).abs()).collect());
        if variation <= 0.0015 {
            for (row, stable) in (gap.first..gap.stop).zip(&mut stable) {
                *stable += usize::from(finite(packet.at(row, track)));
            }
        }
    }
    match stable.into_iter().min().unwrap_or(0) {
        0 => Geometry::Variable,
        1 | 2 => Geometry::SteadyOne,
        _ => Geometry::SteadyThree,
    }
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    let mid = values.len() / 2;
    if values.len() % 2 == 0 {
        (values[mid - 1] + values[mid]) * 0.5
    } else {
        values[mid]
    }
}

fn float32(point: Point) -> Point {
    point.map(|value| f64::from(value as f32))
}

/// Mix rounded proposals. Taper only where the alternative has a dropout,
/// with the frozen virtual endpoints outside the requested gap.
fn blend(out: &mut [Point], alternative: &[Point], fraction: f64, fps: f64) -> Option<f64> {
    let missing: Vec<_> = alternative
        .iter()
        .enumerate()
        .filter_map(|(i, &point)| (!finite(point)).then_some(i))
        .collect();
    let width = alternative.len();
    let fade = (fps * 0.08).round_ties_even().max(1.0);
    let mut sum = 0.0;
    let mut paired = 0;
    for (i, (base, &alternative)) in out.iter_mut().zip(alternative).enumerate() {
        let alternative = float32(alternative);
        if !finite(alternative) {
            continue;
        }
        if !finite(*base) {
            *base = alternative;
            continue;
        }
        let taper = if missing.is_empty() {
            1.0
        } else {
            let index = missing.partition_point(|&row| row < i);
            let left = if index == 0 {
                i + width
            } else {
                i - missing[index - 1]
            };
            let right = missing.get(index).copied().unwrap_or(2 * width) - i;
            let phase = (left.min(right) as f64 / fade).min(1.0);
            phase * phase * (3.0 - 2.0 * phase)
        };
        let base_mass = 1.0 - fraction + fraction * (1.0 - taper);
        let alternative_mass = fraction * taper;
        let total = base_mass + alternative_mass;
        sum += norm(sub(alternative, *base));
        paired += 1;
        *base = float32(add(
            scale(*base, base_mass / total),
            scale(alternative, alternative_mass / total),
        ));
    }
    (paired > 0).then(|| 0.5 * (sum / f64::from(paired)))
}

pub(super) fn fill(packet: &Packet, relations: &super::e1::Relations<'_>, gap: Gap, base: &Prediction) -> Prediction {
    let mut result = Prediction::empty(gap.len());
    if gap.len() == 0 {
        return result;
    }
    result.xyz = base.xyz.iter().copied().map(float32).collect();
    result.rehearsal_frames = base.rehearsal_frames;
    let recorded = &relations.visible[gap.track];
    let duration = Duration::from_seconds(gap.len() as f64 / packet.fps);
    let edge = gap.first == 0
        || gap.stop == packet.frames
        || !finite(packet.at(gap.first - 1, gap.track))
        || !finite(packet.at(gap.stop, gap.track));
    let geometry = geometry(packet, gap, recorded);
    let mut estimate = base.error;
    if let Some((alternative, fraction)) = route(duration, geometry, edge) {
        let points = match alternative {
            Alternative::C1 => super::c1::fill(packet, relations.visible, gap).xyz,
            Alternative::Analogue => analogue::predict(packet, relations, gap, recorded),
        };
        if let Some(disagreement) = blend(&mut result.xyz, &points, fraction, packet.fps) {
            estimate = Some(estimate.map_or(disagreement, |base| base.max(disagreement)));
        }
    }
    if result.xyz.iter().copied().any(finite) {
        result.error = estimate;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::super::{Kind, MISSING, e1};
    use super::*;

    fn scene(first: usize, stop: usize, swing: f64) -> Packet {
        let gap = Gap {
            track: 0,
            first,
            stop,
        };
        let offsets = [
            [0.0, 0.0, 0.0],
            [0.125, 0.0, 0.0],
            [0.0, 0.125, 0.0],
            [0.0, 0.0, 0.125],
            [-0.125, 0.0, 0.0],
        ];
        let mut points = Vec::new();
        for row in 0..140 {
            let drift = [
                row as f64 / 256.0,
                (row % 17) as f64 / 512.0,
                (row % 11) as f64 / 256.0,
            ];
            let target = [
                0.03125 + swing * ((row * 13 % 17) as f64 - 8.0) / 8192.0,
                0.015625 + swing * ((row * 11 % 13) as f64 - 6.0) / 8192.0,
                0.0625 + swing * ((row * 7 % 11) as f64 - 5.0) / 8192.0,
            ];
            let mut points_in_row = offsets.map(|offset| add(drift, offset));
            points_in_row[0] = if (first..stop).contains(&row) {
                MISSING
            } else {
                add(drift, target)
            };
            if (66..77).contains(&row) {
                points_in_row[4] = MISSING;
            }
            points.extend(points_in_row);
        }
        let packet = Packet {
            points: points.into(),
            frames: 140,
            kinds: vec![Kind::Set; 5],
            fps: 100.0,
            gaps: vec![gap],
            selected: vec![gap.track],
        };
        let (mut ordered, map) = packet.canonical(1);
        let track = map[gap.track];
        ordered.gaps.push(Gap { track, ..gap });
        ordered.selected.push(track);
        ordered
    }

    #[test]
    fn recovered_points_match_frozen_sol() {
        // The first scene has exact analogue-distance ties and a donor dropout.
        // The other scenes select C1 via variable distances and a one-sided gap.
        // Samples come from the frozen Python arm on float32 input.
        let cases = [
            (
                55,
                92,
                1.0,
                [0.2848430574, 0.0433300026, 0.0859691650],
            ),
            (
                55,
                92,
                24.0,
                [0.2775941193, 0.0511291772, 0.0872174874],
            ),
            (
                0,
                37,
                1.0,
                [0.0701100603, 0.0350376144, 0.1016578525],
            ),
        ];
        for (first, stop, swing, expected) in cases {
            let packet = scene(first, stop, swing);
            let gap = packet.gaps[0];
            let visible = super::super::rows::visibility(&packet);
            let relations = e1::Relations::new(&visible);
            let base = e1::fill(&packet, &relations, gap);
            let result = fill(&packet, &relations, gap, &base);
            assert!(result.xyz.iter().copied().all(finite));
            assert!(
                norm(sub(result.xyz[10], expected)) < 1e-7,
                "{:?}",
                result.xyz[10]
            );
            assert!(result.error.unwrap() >= base.error.unwrap());
        }
    }

    #[test]
    fn recovery_reports_only_the_open_packets_error_evidence() {
        let packet = scene(55, 65, 1.0);
        let gap = packet.gaps[0];
        let visible = super::super::rows::visibility(&packet);
        let relations = e1::Relations::new(&visible);
        let mut base = e1::fill(&packet, &relations, gap);
        base.error = Some(0.0125);
        assert_eq!(fill(&packet, &relations, gap, &base).error, base.error);
        base.error = None;
        assert_eq!(fill(&packet, &relations, gap, &base).error, None);
    }

    #[test]
    fn dropout_taper_preserves_alternative_when_base_is_missing() {
        let mut base = [[0.0; 3], [0.0; 3], MISSING, [0.0; 3]];
        let alternative = [[1.0; 3], MISSING, [1.0; 3], [1.0; 3]];
        blend(&mut base, &alternative, 0.5, 25.0);
        assert_eq!(base, [[0.25; 3], [0.0; 3], [1.0; 3], [0.5; 3]]);
    }
}
