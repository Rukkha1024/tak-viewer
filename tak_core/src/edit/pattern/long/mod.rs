//! N02 bilateral rule. The incumbent solves the whole action first. Only
//! eligible, strictly above-15-second set gaps enter this module.
mod astra;
mod hinge_eigen;
pub(super) mod names;
pub(super) mod numeric;
mod prepared;
mod sol;
mod sol_svd;
mod triangle;

pub use names::{DECLARATION, MARKERS};
pub use prepared::PreparedLong;

use super::{band, finite, Band, Gap, Kind, Packet, Point, Prediction};
use names::region;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Best,
    Conservative,
}

#[derive(Default)]
pub struct LongProfile {
    pub sol: Duration,
    pub astra: Duration,
    pub triangles: Duration,
    pub envelope_and_join: Duration,
    pub astra_tied_frames: usize,
    pub astra_collinear_pose_rows: usize,
    pub sol_rank_deficient_frames: usize,
}

pub(in crate::edit) fn is_long(packet: &Packet, gap: Gap) -> bool {
    band(gap.len(), packet.fps) == Band::Extended && packet.kinds[gap.track] == Kind::Set
}

fn route(bone: &str, support: usize, variant: Variant) -> usize {
    let region = region(bone);
    if variant == Variant::Conservative && matches!(region, "head" | "thorax") {
        return 0;
    }
    match (support, region) {
        (0, "foot") => 8,
        (0, "hand") => 12,
        (0, "head") => 2,
        (0, "pelvis") => 15,
        (0, "shank") => 10,
        (0, "thigh") => 12,
        (0, "upper_arm") => 6,
        (0, _) => 7,
        (1, "foot") => 11,
        (1, "pelvis") => 16,
        (1, "shank") => 15,
        (1, "thigh") => 13,
        (1, "upper_arm") => 15,
        (1, _) => 10,
        (2, "forearm") => 1,
        (2, _) => 16,
        (3, "head") => 10,
        (3, "pelvis") => 5,
        (3, "thorax") => 8,
        (3, _) => 9,
        _ => 7,
    }
}

fn through_15_route(bone: &str) -> usize {
    match region(bone) {
        "foot" | "pelvis" => 14,
        "forearm" => 11,
        "hand" | "upper_arm" => 12,
        "head" => 9,
        "shank" => 15,
        "thigh" => 13,
        "thorax" => 16,
        _ => 14,
    }
}

const WEIGHTS: [(f32, f32); 15] = [
    (0.0, 0.0),
    (0.0, 0.25),
    (0.25, 0.0),
    (0.0, 0.5),
    (0.25, 0.25),
    (0.5, 0.0),
    (0.0, 0.75),
    (0.25, 0.5),
    (0.5, 0.25),
    (0.75, 0.0),
    (0.0, 1.0),
    (0.25, 0.75),
    (0.5, 0.5),
    (0.75, 0.25),
    (1.0, 0.0),
];

fn join_table(fps: f64) -> Vec<f32> {
    let fade = (fps * 0.25).round_ties_even().max(1.0) as usize;
    (0..=fade).map(|distance| {
        (0.5 - 0.5 * (std::f64::consts::PI * distance as f64 / fade as f64).cos()) as f32
    }).collect()
}

fn mix(base: Point, a: Point, s: Point, (wa, ws): (f32, f32), fade: f32) -> Point {
    let has_base = finite(base);
    let has_a = finite(a);
    let has_s = finite(s);
    std::array::from_fn(|i| {
        let base = if has_base {
            base[i]
        } else if a[i].is_finite() {
            a[i]
        } else {
            s[i]
        } as f32;
        let da = if has_a { a[i] as f32 - base } else { 0.0 };
        let ds = if has_s { s[i] as f32 - base } else { 0.0 };
        f64::from(base + fade * (wa * da + ws * ds))
    })
}

/// Apply the named rule to estimates from the immutable incumbent snapshot.
/// Missing observations in `packet` must already be represented by NaNs.
/// Eligibility derives the signature from structural names and the declaration.
/// A packet adapter with an independently unknown signature passes no declaration.
pub fn refine(
    packet: &Packet,
    declaration: Option<&str>,
    marker_names: &[Option<&str>],
    variant: Variant,
    predictions: &mut [Prediction],
    profile: Option<&mut LongProfile>,
) {
    refine_with_width(packet, declaration, marker_names, variant, super::action_width(), predictions, profile);
}

#[doc(hidden)]
pub fn refine_with_width(
    packet: &Packet,
    declaration: Option<&str>,
    marker_names: &[Option<&str>],
    variant: Variant,
    width: usize,
    predictions: &mut [Prediction],
    profile: Option<&mut LongProfile>,
) {
    if !packet.gaps.iter().any(|&gap| is_long(packet, gap)) {
        return;
    }
    let Some(prepared) = PreparedLong::new(packet, declaration, marker_names, None) else {
        return;
    };
    refine_prepared(packet, &prepared, variant, width, predictions, profile);
}

/// Prepare whole-document distances. Reuse only with the same immutable observations.
pub(super) fn prepare(
    packet: &Packet,
    declaration: Option<&str>,
    marker_names: &[Option<&str>],
    visible: &std::sync::Arc<Vec<super::rows::Rows>>,
    previous: Option<(&PreparedLong, &[bool])>,
) -> Option<PreparedLong> {
    if band(packet.frames, packet.fps) != Band::Extended {
        return None;
    }
    let prepared = PreparedLong::new(packet, declaration, marker_names, Some(visible))?;
    if let Some((prior, unchanged)) = previous {
        prepared.reuse_limits(prior, unchanged);
    }
    prepared.warm(packet, 1);
    Some(prepared)
}

/// Refine one action against the observations used by `prepare`.
pub fn refine_prepared(
    packet: &Packet,
    prepared: &PreparedLong,
    variant: Variant,
    width: usize,
    predictions: &mut [Prediction],
    profile: Option<&mut LongProfile>,
) {
    let methods = methods(packet, prepared, variant);
    if methods.iter().any(|&method| method != 0) {
        let estimates = propose(packet, prepared, &methods, width.min(4), profile.is_some());
        apply(packet, estimates, &prepared.fade, predictions, profile);
    }
}

/// Run the two independent parts of one press, then join them in request order.
/// Only the parity check comes here, through `replay_press`. The app runs `composition` instead.
/// Every `unwrap` takes an answer of the two jobs started just before it. A crash in a job passes through.
#[doc(hidden)]
pub fn press(
    packet: &Packet,
    prepared: Option<&PreparedLong>,
    declaration: Option<&str>,
    marker_names: &[Option<&str>],
    variant: Variant,
    width: usize,
    incumbent: impl FnOnce(usize) -> Vec<Prediction> + Send,
    profile: Option<&mut LongProfile>,
) -> Vec<Prediction> {
    if !packet.gaps.iter().any(|&gap| is_long(packet, gap)) {
        return incumbent(width);
    }
    let warm = prepared.is_some();
    let cold;
    let prepared = if let Some(prepared) = prepared {
        prepared
    } else {
        let Some(value) = PreparedLong::new(packet, declaration, marker_names, None) else {
            return incumbent(width);
        };
        cold = value;
        &cold
    };
    let methods = methods(packet, prepared, variant);
    if methods.iter().all(|&method| method == 0) {
        return incumbent(width);
    }
    let timings = profile.is_some();
    let width = width.clamp(1, 8);
    let incumbent_width = if width >= 3 && packet.gaps.iter().any(|gap| packet.kinds[gap.track] != Kind::Set) {
        (3 * width).div_ceil(4).min(width - 1)
    } else {
        width.div_ceil(3)
    };
    let (mut predictions, estimates) = if width == 1 {
        (incumbent(1), propose(packet, prepared, &methods, 1, timings))
    } else if warm {
        let target_width = width.div_ceil(2);
        let incumbent = Mutex::new(Some(incumbent));
        let mut parts = crate::par::par_map_at_most(&[true, false], 2, |&base| {
            if base {
                let solve = incumbent.lock().unwrap().take().unwrap();
                let predictions = solve(target_width);
                let targets = propose_targets(packet, prepared, &methods, target_width, timings);
                (Some((predictions, targets)), None)
            } else {
                (None, Some(propose_sol(packet, prepared, &methods, width - target_width, timings)))
            }
        }).into_iter();
        let (predictions, targets) = parts.next().unwrap().0.unwrap();
        let (sol, sol_rank_deficient_frames, sol_time) = parts.next().unwrap().1.unwrap();
        (predictions, Estimates { sol, targets, sol_time, sol_rank_deficient_frames })
    } else {
        // Count both callers and their helpers inside the same process budget.
        let incumbent = Mutex::new(Some(incumbent));
        let mut parts = crate::par::par_map_at_most(&[true, false], 2, |&base| {
            if base {
                let solve = incumbent.lock().unwrap().take().unwrap();
                (Some(solve(incumbent_width)), None)
            } else {
                (None, Some(propose(packet, prepared, &methods, width - incumbent_width, timings)))
            }
        }).into_iter();
        (parts.next().unwrap().0.unwrap(), parts.next().unwrap().1.unwrap())
    };
    apply(packet, estimates, &prepared.fade, &mut predictions, profile);
    predictions
}

fn methods(packet: &Packet, prepared: &PreparedLong, variant: Variant) -> Vec<usize> {
    let names = &prepared.names;
    packet.gaps.iter().map(|&g| {
        if !is_long(packet, g) {
            return 0;
        }
        route(names.astra(g.track), count_support(packet, names, g), variant)
    }).collect()
}

fn count_support(packet: &Packet, names: &names::Names, g: Gap) -> usize {
        let tag = names.astra(g.track);
        let same_bone: Vec<_> = names
            .tracks
            .iter()
            .copied()
            .filter(|&i| i != g.track && names.astra(i) == tag)
            .collect();
        (g.first..g.stop)
            .map(|f| {
                same_bone
                    .iter()
                    .filter(|&&i| finite(packet.at(f, i)))
                    .count()
            })
            .min()
            .unwrap()
            .min(3)
}

struct Target {
    index: usize,
    method: usize,
    astra: Vec<Point>,
    triangle: Option<Vec<Point>>,
    limits: Vec<(usize, f32, f32)>,
    phases: LongProfile,
}

struct Estimates {
    sol: Vec<Vec<Point>>,
    targets: Vec<Target>,
    sol_time: Duration,
    sol_rank_deficient_frames: usize,
}

fn propose_sol(
    packet: &Packet, prepared: &PreparedLong, methods: &[usize], width: usize, timings: bool,
) -> (Vec<Vec<Point>>, usize, Duration) {
    let started = timings.then(Instant::now);
    // All gaps still contribute to the Sol rehearsal context.
    let (points, rank_deficient) = sol::propose(packet, prepared, methods, width);
    (points, rank_deficient, started.map_or(Duration::ZERO, |start| start.elapsed()))
}

fn propose(
    packet: &Packet, prepared: &PreparedLong, methods: &[usize], width: usize, timings: bool,
) -> Estimates {
    let solve = |width| propose_sol(packet, prepared, methods, width, timings);
    let targets = |width| propose_targets(packet, prepared, methods, width, timings);
    if width < 3 {
        let (sol, sol_rank_deficient_frames, sol_time) = solve(width);
        return Estimates { sol, targets: targets(width), sol_time, sol_rank_deficient_frames };
    }
    let target_width = width.div_ceil(3);
    let mut parts = crate::par::par_map_at_most(&[true, false], 2, |&is_sol| {
        if is_sol {
            (Some(solve(width - target_width)), None)
        } else {
            (None, Some(targets(target_width)))
        }
    }).into_iter();
    let (sol, sol_rank_deficient_frames, sol_time) = parts.next().unwrap().0.unwrap();
    Estimates { sol, targets: parts.next().unwrap().1.unwrap(), sol_time, sol_rank_deficient_frames }
}

fn propose_targets(
    packet: &Packet, prepared: &PreparedLong, methods: &[usize], width: usize, timings: bool,
) -> Vec<Target> {
    let names = &prepared.names;
    let mark = || timings.then(Instant::now);
    let jobs: Vec<_> = methods.iter().enumerate().filter_map(|(i, &method)| {
        (method != 0).then_some((i, method))
    }).collect();
    let bases = astra::BasisCache::default();
    crate::par::par_map_at_most(&jobs, width, |&(index, method)| {
        let g = packet.gaps[index];
        let mut phases = LongProfile::default();

        let started = mark();
        let recorded = &prepared.visible[g.track];
        let astra = astra::reconstruct(
            packet, g, names, recorded, &bases, &mut phases.astra_tied_frames,
            timings.then_some(&mut phases.astra_collinear_pose_rows),
        );
        if let Some(started) = started {
            phases.astra = started.elapsed();
        }

        let started = mark();
        let triangle =
            (method >= WEIGHTS.len()).then(|| triangle::measured(packet, g, names, recorded, false).0);
        if let Some(started) = started {
            phases.triangles = started.elapsed();
        }

        let started = mark();
        let limits = triangle::envelope(packet, g, prepared);
        if let Some(started) = started {
            phases.envelope_and_join = started.elapsed();
        }
        Target { index, method, astra, triangle, limits, phases }
    })
}

pub struct Bilateral {
    pub k01: Vec<Point>,
    pub astra: Vec<Point>,
    pub sol: Vec<Point>,
    pub triangle: Vec<Point>,
    pub first_triangle: Vec<Point>,
    pub best: Vec<Point>,
}

/// Evaluate the frozen N02 proposals for the full comparison bank, or
/// only those needed to place the routed parent.
pub(super) fn composition(
    p: &Packet, base: &[Prediction], declaration: Option<&str>, marker_names: &[Option<&str>],
    named_bank: bool, width: usize,
) -> Bilateral {
    composition_with_cache(p, base, declaration, marker_names, named_bank, width, None)
}

pub(super) fn composition_with_cache(
    p: &Packet, base: &[Prediction], declaration: Option<&str>, marker_names: &[Option<&str>],
    named_bank: bool, width: usize, cached: Option<&PreparedLong>,
) -> Bilateral {
    let incumbent: Vec<_> = base.iter().flat_map(|prediction| prediction.xyz.iter().copied())
        .map(numeric::f32_point).collect();
    let empty = || vec![super::MISSING; incumbent.len()];
    let mut out = Bilateral {
        astra: empty(), sol: empty(), triangle: empty(), first_triangle: empty(),
        k01: incumbent.clone(), best: incumbent.clone(),
    };
    if !p.gaps.iter().any(|g| p.kinds[g.track] == Kind::Set &&
        (named_bank || matches!(band(g.len(), p.fps), Band::Long | Band::Extended)))
    {
        return out;
    }
    let cold;
    let prepared = if let Some(cached) = cached { cached } else {
        let Some(value) = PreparedLong::new(p, declaration, marker_names, None) else { return out; };
        cold = value;
        &cold
    };
    let available: Vec<_> = p.gaps.iter().map(|g| {
        if p.kinds[g.track] != Kind::Set { return 0; }
        let tag = prepared.names.astra(g.track);
        match band(g.len(), p.fps) {
            Band::Long => through_15_route(tag),
            Band::Extended => route(tag, count_support(p, &prepared.names, *g), Variant::Best),
            _ if named_bank => 1,
            _ => 0,
        }
    }).collect();
    let (solutions, _) = sol::propose(p, &prepared, &available, width);
    let bases = astra::BasisCache::default();
    let mut at = 0;
    for (index, (&g, &method)) in p.gaps.iter().zip(&available).enumerate() {
        let end = at + g.len();
        if method != 0 {
            let recorded = &prepared.visible[g.track];
            let astra = astra::reconstruct(p, g, &prepared.names, recorded, &bases, &mut 0, None);
            let (tri, first) = if named_bank || method >= WEIGHTS.len() {
                triangle::measured(p, g, &prepared.names, recorded, named_bank)
            } else {
                (vec![super::MISSING; g.len()], vec![super::MISSING; g.len()])
            };
            let sol = &solutions[index];
            out.astra[at..end].copy_from_slice(&astra);
            out.sol[at..end].copy_from_slice(sol);
            out.triangle[at..end].copy_from_slice(&tri);
            if named_bank { out.first_triangle[at..end].copy_from_slice(&first); }
            if matches!(band(g.len(), p.fps), Band::Long | Band::Extended) {
                let limits = triangle::envelope(p, g, &prepared);
                let left = g.first > 0 && finite(p.at(g.first - 1, g.track));
                let right = g.stop < p.frames && finite(p.at(g.stop, g.track));
                for i in 0..g.len() {
                    let mut distance = prepared.fade.len() - 1;
                    if left { distance = distance.min(i); }
                    if right { distance = distance.min(g.len() - 1 - i); }
                    let old = incumbent[at + i];
                    let new = if method >= WEIGHTS.len() {
                        let weight = if method == 15 { 1.0 } else { 0.5 };
                        mix(old, tri[i], tri[i], (weight, 0.0), prepared.fade[distance])
                    } else {
                        mix(old, astra[i], sol[i], WEIGHTS[method], prepared.fade[distance])
                    };
                    if triangle::risk(p, g.first + i, new, astra[i], sol[i], &limits) <= 100.0 || !finite(old) {
                        out.best[at + i] = new;
                    }
                }
            }
        }
        at = end;
    }
    out
}

fn apply(
    packet: &Packet, estimates: Estimates, table: &[f32], predictions: &mut [Prediction],
    mut profile: Option<&mut LongProfile>,
) {
    if let Some(p) = profile.as_deref_mut() {
        p.sol += estimates.sol_time;
        p.sol_rank_deficient_frames += estimates.sol_rank_deficient_frames;
    }
    for Target { index, method, astra, triangle, limits, phases } in estimates.targets {
        let g = packet.gaps[index];
        let s = &estimates.sol[index];
        let started = profile.is_some().then(Instant::now);
        let left = g.first > 0 && finite(packet.at(g.first - 1, g.track));
        let right = g.stop < packet.frames && finite(packet.at(g.stop, g.track));
        let fade = table.len() - 1;
        let prediction = &mut predictions[index];
        prediction.long_replaced.resize(g.len(), false);
        for (i, point) in prediction.xyz.iter_mut().enumerate() {
            let mut distance = fade;
            if left {
                distance = distance.min(i);
            }
            if right {
                distance = distance.min(g.len() - 1 - i);
            }
            let new = if let Some(tri) = &triangle {
                mix(
                    *point,
                    tri[i],
                    tri[i],
                    (if method == 15 { 1.0 } else { 0.5 }, 0.0),
                    table[distance],
                )
            } else {
                mix(*point, astra[i], s[i], WEIGHTS[method], table[distance])
            };
            let risk = triangle::risk(packet, g.first + i, new, astra[i], s[i], &limits);
            if risk <= 100.0 || !finite(*point) {
                prediction.long_replaced[i] = finite(new)
                    && new.map(|v| (v as f32).to_bits()) != point.map(|v| (v as f32).to_bits());
                *point = new;
            }
        }
        if let (Some(p), Some(started)) = (profile.as_deref_mut(), started) {
            p.astra += phases.astra;
            p.astra_tied_frames += phases.astra_tied_frames;
            p.astra_collinear_pose_rows += phases.astra_collinear_pose_rows;
            p.triangles += phases.triangles;
            p.envelope_and_join += phases.envelope_and_join + started.elapsed();
        }
    }
}

#[cfg(test)]
mod tests;
