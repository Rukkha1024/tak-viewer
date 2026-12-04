use super::super::{finite, math::*, rows::Rows, Gap, Packet, Point, MISSING};
use super::names::{astra_neighbours, region, Names};
use super::numeric::*;
use super::PreparedLong;

fn relative_key<'a>(name: &'a str, target: &str) -> (u8, &'a str) {
    let sided = |c| c == b'L' || c == b'R';
    if sided(name.as_bytes()[0]) && sided(target.as_bytes()[0]) {
        (
            u8::from(name.as_bytes()[0] != target.as_bytes()[0]),
            &name[1..],
        )
    } else {
        (2, name)
    }
}

pub(super) fn measured(
    packet: &Packet, gap: Gap, names: &Names, recorded: &Rows, first_triangle: bool,
) -> (Vec<Point>, Vec<Point>) {
    let empty = || vec![MISSING; gap.len()];
    let t = gap.track;
    if recorded.len() < 24 {
        return (empty(), empty());
    }
    let recorded = recorded.linspace(144);
    let tag = names.astra(t);
    let target = names.name(t);
    let neighbours = astra_neighbours(tag);
    let mut candidates = Vec::new();
    for &i in &names.tracks {
        if i == t {
            continue;
        }
        let point = names.name(i);
        let bone = names.astra(i);
        let crossing = matches!(point, "LASI" | "RASI" | "LPSI" | "RPSI")
            || matches!(region(tag), "forearm" | "upper_arm" | "hand")
                && matches!(point, "LWRA" | "LWRB" | "RWRA" | "RWRB");
        if bone != tag && !neighbours.contains_key(bone) && !crossing {
            continue;
        }
        let seen = recorded
            .iter()
            .filter(|&&f| finite(packet.at(f, i)))
            .count();
        let inside = (gap.first..gap.stop)
            .filter(|&f| finite(packet.at(f, i)))
            .count();
        if seen * 5 < recorded.len() * 4 || inside * 4 < gap.len() * 3 {
            continue;
        }
        let mut distances: Vec<_> = recorded
            .iter()
            .map(|&f| norm(sub(packet.at(f, i), packet.at(f, t))))
            .collect();
        let spread = spread(&mut distances);
        candidates.push((bone != tag, spread, relative_key(point, target), i));
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    let ids: Vec<_> = candidates.iter().take(7).map(|x| x.3).collect();
    let block = (recorded.len() / 4).max(1);
    let mut best = None;
    let mut first = None;
    for (i, &a) in ids.iter().enumerate() {
        for (j, &b) in ids.iter().enumerate().skip(i + 1) {
            for &c in &ids[j + 1..] {
                let mut groups = [Vec::new(), Vec::new()];
                let mut all = Vec::new();
                for (row, &frame) in recorded.iter().enumerate() {
                    let origin = packet.at(frame, a);
                    let axes = basis(
                        origin,
                        packet.at(frame, b),
                        packet.at(frame, c),
                        1e-6,
                        0.008,
                    );
                    let y = matvec(transpose(axes), sub(packet.at(frame, t), origin));
                    if finite(y) {
                        groups[row / block % 2].push(y);
                        all.push(y);
                    }
                }
                if groups.iter().any(|g| g.len() < 8) {
                    continue;
                }
                let center = groups.each_ref().map(|group| median_point(group));
                let residual = groups
                    .iter()
                    .enumerate()
                    .flat_map(|(i, g)| g.iter().map(move |&y| norm(sub(y, center[1 - i]))))
                    .collect();
                let score = quantile(residual, 0.9);
                if first_triangle && first.is_none() {
                    first = Some(([a, b, c], median_point(&all)));
                }
                if best.as_ref().is_none_or(|(old, _, _)| score < *old) {
                    best = Some((score, [a, b, c], median_point(&all)));
                }
            }
        }
    }
    let Some((_, [a, b, c], offset)) = best else {
        return (empty(), empty());
    };
    let place = |[a, b, c]: [usize; 3], offset: Point| (gap.first..gap.stop)
        .map(|frame| {
            let origin = packet.at(frame, a);
            let axes = triangle32(origin, packet.at(frame, b), packet.at(frame, c));
            f32_point(add(origin, matvec(axes, offset)))
        })
        .collect();
    (place([a, b, c], offset), first.map_or_else(Vec::new, |(tri, initial)| place(tri, initial)))
}

pub(super) fn envelope(
    packet: &Packet,
    gap: Gap,
    prepared: &PreparedLong,
) -> Vec<(usize, f32, f32)> {
    let t = gap.track;
    if prepared.visible[t].len() < 12 {
        return Vec::new();
    }
    let names = &prepared.names;
    let mut ranked = Vec::new();
    for &i in &names.tracks {
        if i == t || !prepared.visible[i].intersects(gap.first..gap.stop) {
            continue;
        }
        let Some(limits) = prepared.limits(packet, t, i) else { continue; };
        ranked.push((
            limits.spread,
            relative_key(names.name(i), names.name(t)),
            i,
            limits.lo,
            limits.hi,
        ));
    }
    ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    ranked
        .into_iter()
        .take(3)
        .map(|(_, _, i, lo, hi)| (i, lo, hi))
        .collect()
}

pub(super) fn risk(
    packet: &Packet,
    frame: usize,
    point: Point,
    a: Point,
    s: Point,
    limits: &[(usize, f32, f32)],
) -> f32 {
    let disagreement = norm32(sub32(a, s)) * 1000.0 * 0.5;
    limits
        .iter()
        .fold(disagreement.max(0.0), |risk, &(i, lo, hi)| {
            let distance = norm32(sub32(point, packet.at(frame, i))) * 1000.0;
            risk.max(lo - distance).max(distance - hi)
        })
}
