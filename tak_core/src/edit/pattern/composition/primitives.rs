//! The original K01 formula, set geometry and independent short formulas
//! exposed in canonical UID order for N16's family vote.
use super::Metadata;
use crate::edit::pattern::{
    astra, c1, e1, rows, Gap, Observed, Packet, Point, SetGeometry, MISSING,
};
use std::collections::BTreeMap;

pub struct Components {
    pub geometry: Vec<Point>,
    pub e1: Vec<Point>,
    pub e1_rigid: Vec<Point>,
    pub e1_global: Vec<Point>,
    pub e1_local: Vec<Point>,
    pub e1_motion: Vec<Point>,
    pub c1: Vec<Point>,
    pub pose_kernel: Vec<Point>,
}

const MAX_BANK_ROWS: usize = 60_000;
type Key = (usize, usize, usize);
type Formula = [Vec<Point>; 7];

#[derive(Default)]
pub(in crate::edit) struct PreparedComponents {
    formulas: BTreeMap<Key, Formula>,
}

impl PreparedComponents {
    pub(in crate::edit) fn new(p: &Packet, m: &Metadata<'_>, seen: &Observed) -> Self {
        let mut groups = BTreeMap::<(usize, usize), Vec<Gap>>::new();
        for (track, observations) in seen.visible.iter().enumerate() {
            if observations.is_empty() {
                continue;
            }
            let mut last = 0;
            for run in observations
                .runs()
                .iter()
                .cloned()
                .chain(std::iter::once(p.frames..p.frames))
            {
                if (run.start - last) as f64 / p.fps >= 14.95 {
                    groups.entry((last, run.start)).or_default().push(Gap {
                        track,
                        first: last,
                        stop: run.start,
                    });
                }
                last = run.end;
            }
        }
        let mut gaps = Vec::new();
        let mut cells = 0;
        for group in groups.values().filter(|g| g.len() >= 3) {
            let needed = group.iter().map(|g| g.len()).sum::<usize>();
            if needed + cells <= MAX_BANK_ROWS {
                gaps.extend_from_slice(group);
                cells += needed;
            }
        }
        if gaps.is_empty() {
            return Self::default();
        }
        let prepared = formulas(p, m, &gaps, 1);
        Self {
            formulas: gaps.into_iter().map(key).zip(prepared).collect(),
        }
    }

    pub(in crate::edit) fn bytes(&self) -> usize {
        self.formulas
            .values()
            .flat_map(|arrays| arrays.iter())
            .map(|positions| positions.capacity() * std::mem::size_of::<Point>())
            .sum()
    }
}

fn key(g: Gap) -> Key {
    (g.track, g.first, g.stop)
}

fn formulas(p: &Packet, m: &Metadata<'_>, gaps: &[Gap], width: usize) -> Vec<Formula> {
    if gaps.is_empty() {
        return Vec::new();
    }
    let mut order: Vec<_> = (0..p.tracks()).collect();
    order.sort_by(|&a, &b| m.uids[a].cmp(&m.uids[b]));
    let (mut canonical, restore) = p.project(&order);
    canonical.gaps = gaps
        .iter()
        .map(|g| Gap {
            track: restore[g.track],
            ..*g
        })
        .collect();
    let seen = rows::visibility(&canonical);
    let ranks = e1::RankCache::new(canonical.tracks());
    let relations = ranks.relations(&seen);
    let kernel = astra::KernelCache::default();
    crate::par::par_map_at_most(&canonical.gaps, width, |&g| {
        let (formula, [rigid, global, local, motion]) = e1::bank(&canonical, &relations, g);
        let kernel = astra::kernel_component(&canonical, &kernel, &seen, g);
        let c1 = c1::fill(&canonical, &seen, g);
        [formula.xyz, rigid, global, local, motion, c1.xyz, kernel]
    })
}

pub(super) fn bank(
    p: &Packet,
    m: &Metadata<'_>,
    width: usize,
    observed: &Observed,
    ready: Option<&PreparedComponents>,
) -> Components {
    let order = super::super::uid_order(m.uids);
    let set_columns = order
        .as_deref()
        .and_then(|order| super::super::ordered_set_columns(p, order));
    let fresh;
    let set = if let Some(columns) = set_columns {
        Some(
            observed
                .ordered_set
                .get_or_init(|| SetGeometry::with_columns(p, columns, false)),
        )
    } else if let Some(set) = &observed.set {
        Some(set)
    } else {
        fresh = SetGeometry::new(p, false);
        fresh.as_ref()
    };
    let fitted = set
        .map(|set| set.fill(p, width, None, &observed.query_workspace))
        .unwrap_or_default();
    let mut fitted = fitted.into_iter();
    let mut out = Components {
        geometry: Vec::new(),
        e1: Vec::new(),
        e1_rigid: Vec::new(),
        e1_global: Vec::new(),
        e1_local: Vec::new(),
        e1_motion: Vec::new(),
        c1: Vec::new(),
        pose_kernel: Vec::new(),
    };
    let find = |g| ready.and_then(|r| r.formulas.get(&key(g)));
    let missing: Vec<_> = p
        .gaps
        .iter()
        .copied()
        .filter(|&g| find(g).is_none())
        .collect();
    let mut fresh = formulas(p, m, &missing, width).into_iter();
    for &g in &p.gaps {
        if p.kinds[g.track] == crate::edit::pattern::Kind::Set {
            let estimate = fitted.next().unwrap();
            out.geometry.extend(
                estimate
                    .xyz
                    .into_iter()
                    .zip(estimate.mode)
                    .map(|(xyz, mode)| if mode < 5 { xyz } else { MISSING }),
            );
        } else {
            out.geometry.resize(out.geometry.len() + g.len(), MISSING);
        }
        let fresh_formula;
        let [formula, rigid, global, local, motion, c1, kernel] = if let Some(saved) = find(g) {
            saved
        } else {
            fresh_formula = fresh.next().unwrap();
            &fresh_formula
        };
        out.e1.extend_from_slice(formula);
        out.e1_rigid.extend_from_slice(rigid);
        out.e1_global.extend_from_slice(global);
        out.e1_local.extend_from_slice(local);
        out.e1_motion.extend_from_slice(motion);
        out.pose_kernel.extend_from_slice(kernel);
        out.c1.extend_from_slice(c1);
    }
    out
}
