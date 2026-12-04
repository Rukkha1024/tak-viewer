//! Composition recipe replays on a neutral, jointly erased observation packet.
mod archived_geometry;
mod choice;
mod direction;
mod edge;
mod guard;
mod lookup;
mod primitives;
mod routing;
mod substitute;
mod viewer;

use super::{rows, Packet, Point};
use std::ops::Range;

/// Labels used for reference selection are independent of set-marker anatomy.
pub struct Metadata<'a> {
    pub uids: &'a [String],
    pub names: &'a [String],
    pub segments: &'a [Option<String>],
    pub links: &'a [[String; 2]],
    pub range: Range<usize>,
    pub declaration: Option<&'a str>,
    pub set_names: &'a [Option<String>],
}

pub struct ArchivedViewer {
    pub xyz: Vec<Point>,
    pub references: Vec<Option<Vec<usize>>>,
}

pub fn replay_archived_viewer(packet: &Packet, metadata: &Metadata<'_>) -> ArchivedViewer {
    viewer::predict(packet, metadata, &rows::visibility(packet), 1)
}

pub fn replay_substitution(
    packet: &Packet,
    metadata: &Metadata<'_>,
    routed: &[Point],
    viewer: &[Point],
) -> Vec<Point> {
    substitute::predict(packet, metadata, &rows::visibility(packet), routed, viewer)
}

pub use super::long::Bilateral;
pub use choice::{Choice, RECIPES};
pub use guard::Guarded;
pub use primitives::Components;
pub use routing::Action;
pub(in crate::edit) fn fill_action(
    packet: &Packet,
    metadata: &Metadata<'_>,
    observed: &super::Observed,
    base: &[super::Prediction],
    width: usize,
    prepared: Option<&super::long::PreparedLong>,
    cached: Option<&PreparedComposition>,
) -> Action {
    routing::fill(packet, metadata, observed, base, width, prepared, cached)
}

pub(in crate::edit) struct PreparedComposition {
    limits: guard::PairExtrema,
    alternatives: primitives::PreparedComponents,
}

impl PreparedComposition {
    pub(in crate::edit) fn new(
        p: &Packet,
        m: &Metadata<'_>,
        observed: &super::Observed,
        previous: Option<(&Self, &[bool])>,
    ) -> Self {
        Self {
            limits: guard::PairExtrema::prepare(
                p,
                &observed.visible,
                previous.map(|(old, unchanged)| (&old.limits, unchanged)),
            ),
            alternatives: primitives::PreparedComponents::new(p, m, observed),
        }
    }

    pub(in crate::edit) fn bytes(&self) -> usize {
        self.limits.bytes() + self.alternatives.bytes()
    }
}

pub fn replay_composition(packet: &Packet, metadata: &Metadata<'_>, width: usize) -> Action {
    let order = super::uid_order(metadata.uids);
    let observed = super::Observed::new(packet);
    let base = super::solve_in_uid_order(packet, &observed, width, order.as_deref(), true, None);
    routing::fill(packet, metadata, &observed, &base, width, None, None)
}

pub fn replay_prepared_composition(
    packet: &Packet,
    metadata: &Metadata<'_>,
    width: usize,
) -> Action {
    let order = super::uid_order(metadata.uids);
    let observed = super::Observed::prepare(packet);
    let prepared = PreparedComposition::new(packet, metadata, &observed, None);
    let names: Vec<_> = metadata.set_names.iter().map(Option::as_deref).collect();
    let long = observed.prepare_long(packet, metadata.declaration, &names, None);
    let mut out = routing::fill(
        packet,
        metadata,
        &observed,
        &super::solve_in_uid_order(packet, &observed, width, order.as_deref(), true, None),
        width,
        long.as_ref(),
        Some(&prepared),
    );
    out.retained_bytes = prepared.bytes();
    out
}

pub fn replay_k01_bank(packet: &Packet, metadata: &Metadata<'_>) -> Components {
    primitives::bank(packet, metadata, 1, &super::Observed::new(packet), None)
}

pub fn replay_bilateral(packet: &Packet, metadata: &Metadata<'_>, bank: bool) -> Bilateral {
    let order = super::uid_order(metadata.uids);
    let observed = super::Observed::new(packet);
    let base = super::solve_in_uid_order(packet, &observed, 1, order.as_deref(), true, None);
    let names: Vec<_> = metadata.set_names.iter().map(Option::as_deref).collect();
    super::long::composition(packet, &base, metadata.declaration, &names, bank, 1)
}

pub fn replay_choice(packet: &Packet, metadata: &Metadata<'_>, bank: &[Vec<Point>]) -> Choice {
    choice::choose(packet, metadata, &rows::visibility(packet), bank, None)
}

pub use direction::Directional;
pub use edge::EdgePrediction;

pub fn replay_direction(
    packet: &Packet,
    metadata: &Metadata<'_>,
    base: &[Point],
    proposals: &[Point],
    enabled: &[bool],
) -> Directional {
    direction::check(
        packet,
        metadata,
        &rows::visibility(packet),
        base,
        proposals,
        enabled,
    )
}

pub fn replay_edges(
    packet: &Packet,
    metadata: &Metadata<'_>,
    guarded: &[Point],
    bilateral: &[Point],
) -> EdgePrediction {
    edge::fill(
        packet,
        metadata,
        &rows::visibility(packet),
        guarded,
        bilateral,
    )
}

pub fn replay_guard(
    packet: &Packet,
    metadata: &Metadata<'_>,
    proposal: &[Point],
    challengers: [&[Point]; 4],
    edge_risk: &[f64],
) -> Guarded {
    guard::apply(
        packet,
        metadata,
        &rows::visibility(packet),
        proposal,
        challengers,
        edge_risk,
        None,
    )
}

fn quantile(values: &mut [f64], q: f64) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    values.sort_unstable_by(f64::total_cmp);
    let index = q * (values.len() - 1) as f64;
    let low = index.floor() as usize;
    let high = (low + 1).min(values.len() - 1);
    let fraction = index - low as f64;
    let delta = values[high] - values[low];
    if fraction < 0.5 {
        values[low] + delta * fraction
    } else {
        values[high] - delta * (1.0 - fraction)
    }
}
