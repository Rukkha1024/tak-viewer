//! The N19 composition_long_gap call graph, using only the immutable action.
use super::{
    choice, direction, edge, guard, lookup, primitives, substitute, viewer, Metadata,
    PreparedComposition, RECIPES,
};
use crate::edit::pattern::{finite, long, Kind, Observed, Packet, Point, Prediction, MISSING};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub struct Action {
    pub final_xyz: Vec<Point>,
    pub hard_to_trust: Vec<bool>,
    pub selected_recipe: &'static str,
    pub stages: BTreeMap<&'static str, Duration>,
    pub bank: Option<Vec<Vec<Point>>>,
    pub retained_bytes: usize,
}

fn elapsed<T>(
    stages: &mut BTreeMap<&'static str, Duration>,
    key: &'static str,
    work: impl FnOnce() -> T,
) -> T {
    let start = Instant::now();
    let result = work();
    stages.insert(key, start.elapsed());
    result
}

pub(in crate::edit::pattern) fn fill(
    p: &Packet,
    m: &Metadata<'_>,
    observed: &Observed,
    base: &[Prediction],
    width: usize,
    prepared: Option<&long::PreparedLong>,
    cached: Option<&PreparedComposition>,
) -> Action {
    let rows = &observed.visible;
    let pairs = cached.map(|r| &r.limits);
    let mut stages = BTreeMap::new();
    let compare = choice::eligible(p, m, rows);
    let names: Vec<_> = m.set_names.iter().map(Option::as_deref).collect();
    let bilateral = elapsed(&mut stages, "n02", || {
        long::composition_with_cache(p, base, m.declaration, &names, compare, width, prepared)
    });
    let mut offsets = Vec::with_capacity(p.gaps.len() + 1);
    offsets.push(0);
    for g in &p.gaps {
        offsets.push(offsets.last().unwrap() + g.len());
    }
    let len = *offsets.last().unwrap();
    let range = |index: usize| offsets[index]..offsets[index + 1];
    let mut current = bilateral.k01.clone();
    for (i, g) in p.gaps.iter().enumerate() {
        if g.len() as f64 / p.fps > 15.0 {
            current[range(i)].copy_from_slice(&bilateral.best[range(i)]);
        }
    }
    let mut proposed = current.clone();
    let mut flags = vec![false; len];
    let mut chains: [Vec<Point>; 5] = std::array::from_fn(|_| {
        if compare {
            vec![MISSING; len]
        } else {
            Vec::new()
        }
    });
    let columns = lookup::columns(p, m);
    elapsed(&mut stages, "n07_lookup", || {
        let Some(cols) = &columns else {
            return;
        };
        for (i, g) in p.gaps.iter().enumerate() {
            let seconds = g.len() as f64 / p.fps;
            if p.kinds[g.track] != Kind::Set {
                continue;
            }
            let name = names[g.track].unwrap();
            if seconds > 12.5
                && seconds <= 15.0
                && !["FRM", "WRA", "WRB"].iter().any(|s| name.ends_with(s))
            {
                proposed[range(i)].copy_from_slice(&bilateral.best[range(i)]);
                flags[range(i)].fill(true);
            }
        }
        for [left, right] in [["LASI", "RASI"], ["LPSI", "RPSI"]] {
            for (i, g) in p
                .gaps
                .iter()
                .enumerate()
                .filter(|(_, g)| g.track == cols[left] && g.first > 0 && g.stop < p.frames)
            {
                if !(10.0..=12.5).contains(&(g.len() as f64 / p.fps)) {
                    continue;
                }
                if let Some(other) = p
                    .gaps
                    .iter()
                    .rposition(|h| h.track == cols[right] && h.first == g.first && h.stop == g.stop)
                {
                    for index in [i, other] {
                        proposed[range(index)].copy_from_slice(&bilateral.best[range(index)]);
                        flags[range(index)].fill(true);
                    }
                }
            }
        }
        for chain in lookup::chains(p, cols) {
            let seconds = (chain.stop - chain.first) as f64 / p.fps;
            let short =
                chain.first > 0 && chain.stop < p.frames && (10.0..=12.5).contains(&seconds);
            let ridge = chain.whole(p)
                && ((short && matches!(chain.family, 0 | 1 | 4))
                    || (seconds > 17.5 && seconds < 25.0 && matches!(chain.family, 0 | 1)));
            if short && chain.family == 2 && chain.whole(p) {
                for &i in &chain.gaps {
                    proposed[range(i)].copy_from_slice(&bilateral.best[range(i)]);
                    flags[range(i)].fill(true);
                }
            }
            if !compare && !ridge {
                continue;
            }
            for (method, values) in lookup::synthesize(p, cols, &chain, compare, width) {
                let candidate = match method {
                    lookup::Method::Pose => 0,
                    lookup::Method::Phase => 1,
                    lookup::Method::Ridge => 2,
                    lookup::Method::Constrained => 3,
                    lookup::Method::Mirror => 4,
                };
                let use_ridge = ridge
                    && method == lookup::Method::Ridge
                    && values.iter().any(|row| row.iter().all(|&p| finite(p)));
                if use_ridge {
                    for &i in &chain.gaps {
                        if short {
                            proposed[range(i)].copy_from_slice(&bilateral.best[range(i)]);
                        }
                        flags[range(i)].fill(true);
                    }
                }
                for (at, row) in values.into_iter().enumerate() {
                    let usable = row.iter().all(|&point| finite(point));
                    for (&i, point) in chain.gaps.iter().zip(row) {
                        let cell = offsets[i] + chain.first + at - p.gaps[i].first;
                        if compare {
                            chains[candidate][cell] = point;
                        }
                        if use_ridge && usable {
                            proposed[cell] = point;
                        }
                    }
                }
            }
        }
    });
    let routed = elapsed(&mut stages, "n13_direction", || {
        let mut checked = direction::check(p, m, rows, &bilateral.k01, &proposed, &flags).xyz;
        for (i, point) in checked.iter_mut().enumerate() {
            if !flags[i] {
                *point = current[i];
            }
        }
        checked
    });
    let viewer = elapsed(&mut stages, "viewer", || {
        viewer::predict(p, m, rows, width).xyz
    });
    let guarded = elapsed(&mut stages, "n11", || {
        substitute::predict(p, m, rows, &routed, &viewer)
    });
    let edge = elapsed(&mut stages, "n12", || {
        edge::fill(p, m, rows, &guarded, &bilateral.best)
    });
    if !compare {
        let finish = elapsed(&mut stages, "n14", || {
            guard::apply(
                p,
                m,
                rows,
                &edge.xyz,
                [&guarded, &routed, &current, &viewer],
                &edge.risk_mm,
                pairs,
            )
        });
        return Action {
            final_xyz: finish.xyz,
            hard_to_trust: finish.hard_to_trust,
            selected_recipe: "best",
            stages,
            bank: None,
            retained_bytes: 0,
        };
    }
    let aux = elapsed(&mut stages, "k01_candidates", || {
        primitives::bank(p, m, width, observed, cached.map(|r| &r.alternatives))
    });
    let mut flags = vec![false; len];
    let mut proposed = bilateral.k01.clone();
    if columns.is_some() {
        for (i, g) in p.gaps.iter().enumerate() {
            if p.kinds[g.track] == Kind::Set && 1000.0 * g.len() as f64 / p.fps >= 10000.0 {
                flags[range(i)].fill(true);
                proposed[range(i)].copy_from_slice(&bilateral.best[range(i)]);
            }
        }
    }
    let n06 = elapsed(&mut stages, "n06_bank", || {
        direction::check(p, m, rows, &bilateral.k01, &proposed, &flags).xyz
    });
    let [pose, phase, ridge, constrained, mirror] = chains;
    let bank = vec![
        current,
        edge.xyz,
        bilateral.k01,
        aux.geometry,
        aux.e1,
        aux.e1_rigid,
        aux.e1_local,
        aux.c1,
        aux.pose_kernel,
        bilateral.astra,
        bilateral.sol,
        bilateral.triangle,
        bilateral.first_triangle,
        bilateral.best,
        guarded,
        routed,
        n06,
        pose,
        phase,
        ridge,
        constrained,
        mirror,
        viewer,
    ];
    let pick = elapsed(&mut stages, "n16", || {
        choice::choose(p, m, rows, &bank, pairs)
    });
    let index = RECIPES
        .iter()
        .position(|&name| pick.recipe == name)
        .unwrap();
    let finish = elapsed(&mut stages, "n14", || {
        guard::apply(
            p,
            m,
            rows,
            &bank[index],
            [&bank[14], &bank[15], &bank[0], &bank[22]],
            &edge.risk_mm,
            pairs,
        )
    });
    Action {
        final_xyz: finish.xyz,
        hard_to_trust: finish.hard_to_trust,
        selected_recipe: pick.recipe,
        stages,
        bank: Some(bank),
        retained_bytes: 0,
    }
}
