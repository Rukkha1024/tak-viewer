//! Frozen same-take reconstruction. Packet frame indices are zero-based.
//!
//! The files are named after the research candidates they came from. A code is a folder of the research,
//! `pattern_fill_20261202/<code>_*`. One press goes through the table from top to bottom. Set markers are those of
//! the Skeleton, all others are added or unlabeled. `long`, `lookup` and `direction` go by marker names, so they run
//! only for the conventional set of 39.
//!
//! | File | Method in plain words | Length of the gap | Code |
//! |---|---|---|---|
//! | `geometry` | Markers that keep their distances form groups, joined at measured joints. A hidden group turns as in the six most similar recorded frames | Set markers: 2 to 15 s mixed with `e1`, above alone | `f2b`, `f2c` |
//! | `e1` | Four fits to near markers: rigid, linear, linear per shape, linear with motion. From 0.5 s trials on recorded spans weight them | Other markers above 2 s. First guess for `astra` and `sol` | `e1` |
//! | `astra`, `c1` | Mix of `e1`, the offset to near markers corrected by how these move (`c1`), a smooth fit over similar frames, and the place in the frame of three markers | Up to 2 s, and frames still empty | `i2_router_astra`, `c1` |
//! | `sol` | `e1` mixed with `c1` or with the most similar recorded shapes | Frames still empty | `i2_router_sol` |
//! | `long::astra`, `long::sol` | The five most similar frames around virtual joints, and a fit of all bones at once. Mixed by body part and by how many markers of the bone are seen | Above 15 s, most markers from 12.5 s, some groups from 10 s | `n02` |
//! | `long::triangle` | Place in the frame of three seen markers. Its distance limits also turn down a bad mix | As above | `n02` |
//! | `composition::lookup` | A whole hidden arm or leg takes the shape of similar recorded moments | 10 to 12.5 s, legs also 17.5 to 25 s | `n07`, `n13` |
//! | `composition::direction` | A group turned more than 60 degrees from its recorded shape goes back to the first guess, or is rebuilt from that shape | Up to 15 s, and legs from `lookup` | `n06` |
//! | `composition::viewer`, `substitute` | The fill of v0.82.1 with references it picks itself. Taken where it fits the usual distances clearly better | Seen on both sides | `b0`, `n11` |
//! | `composition::edge` | Tables by length and number of hidden markers pick a guess from above, or a fit that joins the one seen side | Start or end of the recording | `n12` |
//! | `composition::choice` | For a whole group one of 23 guesses, if it fits the others and the recorded distances clearly better than the result so far | Three or more markers hidden together for 14.95 s or more | `n16`, `n17` |
//! | `composition::guard` | A point more than 400 mm outside its recorded distances is replaced or pulled in | All | `n14` |
//!
//! `solve_in_uid_order` runs the first four rows (`k01`), `composition::routing` the others (`n19`).
mod astra;
mod c1;
#[doc(hidden)]
pub mod composition;
mod e1;
mod geometry;
#[doc(hidden)]
pub mod long;
mod math;
mod partition;
mod rows;
mod sol;

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Profile {
    pub incumbent: Duration,
    pub set_query: Duration,
    pub set_rehearsal: Duration,
    pub set_placement: Duration,
    pub targets: Duration,
    pub long: long::LongProfile,
    pub composition: BTreeMap<&'static str, Duration>,
}

fn measured<T>(timer: Option<&mut Duration>, work: impl FnOnce() -> T) -> T {
    let Some(timer) = timer else { return work(); };
    let started = Instant::now();
    let result = work();
    *timer += started.elapsed();
    result
}

pub type Point = [f64; 3];
type Mat3 = [[f64; 3]; 3];
const MISSING: Point = [f64::NAN; 3];

#[inline]
pub(super) fn finite(point: Point) -> bool {
    point.iter().all(|value| value.is_finite())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Set,
    Additional,
    Unlabeled,
}

#[derive(Clone, Copy, Debug)]
pub struct Gap {
    pub track: usize,
    pub first: usize,
    pub stop: usize,
}

impl Gap {
    fn len(self) -> usize {
        self.stop - self.first
    }
}

/// The immutable coordinates observed before the edit. Missing points have three NaN components.
pub struct Packet {
    pub points: Arc<Vec<Point>>,
    pub frames: usize,
    pub kinds: Vec<Kind>,
    pub fps: f64,
    pub gaps: Vec<Gap>,
    pub selected: Vec<usize>,
}

/// Missing tracks stay unmapped. Repeated tracks resolve to the last projection.
fn inverse_columns(tracks: usize, columns: &[usize]) -> Vec<usize> {
    let mut map = vec![usize::MAX; tracks];
    for (new, &old) in columns.iter().enumerate() {
        map[old] = new;
    }
    map
}

impl Packet {
    #[inline]
    fn tracks(&self) -> usize {
        self.kinds.len()
    }

    #[inline]
    fn at(&self, frame: usize, track: usize) -> Point {
        self.points[frame * self.tracks() + track]
    }

    /// Project observations only, retaining row order. Return old-to-new column indices.
    fn project(&self, columns: &[usize]) -> (Self, Vec<usize>) {
        let map = inverse_columns(self.tracks(), columns);
        let points = if columns.iter().copied().eq(0..self.tracks()) {
            self.points.clone()
        } else {
            let mut points = Vec::with_capacity(self.frames * columns.len());
            for row in self.points.chunks_exact(self.tracks()) {
                points.extend(columns.iter().map(|&track| row[track]));
            }
            Arc::new(points)
        };
        (
            Self {
                points,
                frames: self.frames,
                kinds: columns.iter().map(|&track| self.kinds[track]).collect(),
                fps: self.fps,
                gaps: Vec::new(),
                selected: Vec::new(),
            },
            map,
        )
    }

    fn canonical(&self, width: usize) -> (Self, Vec<usize>) {
        // Canonical order is part of the incumbent's donor tie-breaking.
        let mut columns: Vec<_> = (0..self.tracks()).collect();
        let hashes = crate::par::par_map_at_most(&columns, width, |&track| {
            let mut hash = Sha256::new();
            let mut bytes = [0; 12 * 64];
            for start in (0..self.frames).step_by(64) {
                let count = 64.min(self.frames - start);
                for (frame, raw) in bytes[..count * 12].chunks_exact_mut(12).enumerate() {
                    for (field, value) in raw.chunks_exact_mut(4).zip(self.at(start + frame, track)) {
                        field.copy_from_slice(&(value as f32).to_le_bytes());
                    }
                }
                hash.update(&bytes[..count * 12]);
            }
            <[u8; 32]>::from(hash.finalize())
        });
        columns.sort_by_key(|&track| hashes[track]);
        self.project(&columns)
    }
}

struct Canonical {
    packet: Packet,
    map: Vec<usize>,
    visible: Vec<rows::Rows>,
    ranks: e1::RankCache,
}

impl Canonical {
    fn new(packet: &Packet, visible: &[rows::Rows], width: usize) -> Self {
        let (packet, map) = packet.canonical(width);
        let mut reordered = vec![rows::Rows::default(); map.len()];
        for (rows, &track) in visible.iter().zip(&map) {
            reordered[track] = rows.clone();
        }
        let ranks = e1::RankCache::new(visible.len());
        Self { packet, map, visible: reordered, ranks }
    }

    fn for_selection(&self, selected: &[usize]) -> Packet {
        let mut selected: Vec<_> = selected.iter().map(|&track| self.map[track]).collect();
        selected.sort_unstable();
        Packet {
            points: self.packet.points.clone(),
            frames: self.packet.frames,
            kinds: self.packet.kinds.clone(),
            fps: self.packet.fps,
            gaps: Vec::new(),
            selected,
        }
    }
}

struct SetGeometry {
    columns: Vec<usize>,
    map: Vec<usize>,
    model: geometry::Model,
}

impl SetGeometry {
    fn new(packet: &Packet, prepare_offsets: bool) -> Option<Self> {
        let columns: Vec<_> = packet.kinds.iter().enumerate()
            .filter_map(|(i, kind)| (*kind == Kind::Set).then_some(i)).collect();
        if columns.is_empty() {
            return None;
        }
        Some(Self::with_columns(packet, columns, prepare_offsets))
    }

    fn with_columns(packet: &Packet, columns: Vec<usize>, prepare_offsets: bool) -> Self {
        let map = inverse_columns(packet.tracks(), &columns);
        let model = geometry::learn(&geometry::SetPoints::new(packet, &columns), prepare_offsets);
        Self { columns, map, model }
    }

    fn fill(&self, packet: &Packet, width: usize, profile: Option<&mut Profile>, workspace: &Mutex<Vec<Point>>) -> Vec<Prediction> {
        let gaps: Vec<_> = packet.gaps.iter().filter_map(|gap| {
            let track = self.map[gap.track];
            (track != usize::MAX).then_some(Gap { track, ..*gap })
        }).collect();
        geometry::fill(&geometry::SetPoints::new(packet, &self.columns), &self.model, &gaps, width, profile, workspace)
    }
}

/// Immutable preparation shared across actions on the same observations.
pub(super) struct Observed {
    visible: Arc<Vec<rows::Rows>>,
    ranks: e1::RankCache,
    canonical: OnceLock<Canonical>,
    set: Option<SetGeometry>,
    ordered_set: OnceLock<SetGeometry>,
    extended_targets: BTreeMap<(usize, usize, usize), Prediction>,
    query_workspace: Mutex<Vec<Point>>,
}

impl Observed {
    pub(super) fn observed_count(&self, track: usize) -> usize { self.visible[track].len() }

    pub(super) fn visible_runs(&self, track: usize) -> &[std::ops::Range<usize>] {
        self.visible[track].runs()
    }

    pub(super) fn new(packet: &Packet) -> Self {
        let visible = Arc::new(rows::visibility(packet));
        let ranks = e1::RankCache::new(packet.tracks());
        Self {
            visible, ranks, canonical: OnceLock::new(), set: None, ordered_set: OnceLock::new(),
            extended_targets: BTreeMap::new(),
            query_workspace: Mutex::new(Vec::new()),
        }
    }

    pub(super) fn prepare(packet: &Packet) -> Self {
        let mut result = Self::new(packet);
        result.ranks.warm(packet, &result.visible);
        let canonical = result.canonical.get_or_init(|| Canonical::new(packet, &result.visible, 1));
        canonical.ranks.warm(&canonical.packet, &canonical.visible);
        result.set = SetGeometry::new(packet, true);
        result
    }

    pub(super) fn refresh(packet: &Packet, prior: Self, unchanged: &[bool]) -> Self {
        let mut result = Self::new(packet);
        let columns: Vec<_> = unchanged.iter().enumerate().map(|(i, &same)| same.then_some(i)).collect();
        result.ranks.reuse(&prior.ranks, &columns);
        result.ranks.warm(packet, &result.visible);
        let canonical = result.canonical.get_or_init(|| Canonical::new(packet, &result.visible, 1));
        if let Some(old) = prior.canonical.get() {
            let mut old_columns = vec![None; unchanged.len()];
            for (track, &same) in unchanged.iter().enumerate() {
                old_columns[canonical.map[track]] = same.then_some(old.map[track]);
            }
            canonical.ranks.reuse(&old.ranks, &old_columns);
        }
        canonical.ranks.warm(&canonical.packet, &canonical.visible);
        if packet.kinds.iter().zip(unchanged).all(|(&kind, &same)| kind != Kind::Set || same) {
            result.set = prior.set;
            result.ordered_set = prior.ordered_set;
        } else {
            result.set = SetGeometry::new(packet, true);
        }
        result
    }

    pub(super) fn prepare_ordered_set(&self, packet: &Packet, columns: Vec<usize>) {
        self.ordered_set.get_or_init(|| SetGeometry::with_columns(packet, columns, true));
    }

    pub(super) fn prepare_query_workspace(&mut self, packet: &Packet) -> usize {
        const MAX_CELLS: usize = 128_000;
        let columns = packet.kinds.iter().filter(|&&kind| kind == Kind::Set).count();
        let missing = packet.kinds.iter().zip(self.visible.iter())
            .filter(|(&kind, _)| kind == Kind::Set)
            .map(|(_, rows)| packet.frames - rows.len())
            .sum::<usize>().min(packet.frames);
        let workspace = self.query_workspace.get_mut().unwrap();
        workspace.resize((missing * columns).min(MAX_CELLS), MISSING);
        workspace.capacity() * std::mem::size_of::<Point>()
    }

    pub(super) fn prepare_extended_targets(&mut self, packet: &Packet, order: Option<&[usize]>) {
        const MAX_CELLS: usize = 200_000;
        if !extended(packet.frames, packet.fps) {
            return;
        }
        let mut jobs = Vec::new();
        let mut total = 0;
        for (track, rows) in self.visible.iter().enumerate() {
            if packet.kinds[track] == Kind::Set || rows.is_empty() {
                continue;
            }
            let mut first = 0;
            let bounds = rows.runs().iter().map(|run| (run.start, run.end))
                .chain(std::iter::once((packet.frames, packet.frames)));
            for (stop, after) in bounds {
                if extended(stop - first, packet.fps) {
                    total += stop - first;
                    if total > MAX_CELLS {
                        return;
                    }
                    jobs.push(Gap { track, first, stop });
                }
                first = after;
            }
        }
        let relations = self.ranks.relations(&self.visible);
        let relations = if let Some(order) = order { relations.with_uid_order(order) } else { relations };
        self.extended_targets = crate::par::par_map_at_most(&jobs, action_width().min(4), |&gap| {
            ((gap.track, gap.first, gap.stop), e1::fill(packet, &relations, gap))
        }).into_iter().collect();
    }

    pub(super) fn prepare_long(
        &self, packet: &Packet, declaration: Option<&str>, names: &[Option<&str>],
        previous: Option<(&long::PreparedLong, &[bool])>,
    ) -> Option<long::PreparedLong> {
        long::prepare(packet, declaration, names, &self.visible, previous)
    }
}

#[derive(Clone, Debug)]
pub struct Prediction {
    pub xyz: Vec<Point>,
    pub error: Option<f64>,
    pub(super) long_replaced: Vec<bool>,
    rehearsal_frames: usize,
    mode: Vec<u8>,
    confidence: Vec<f64>,
}

impl Prediction {
    fn empty(width: usize) -> Self {
        Self {
            xyz: vec![MISSING; width],
            error: None,
            long_replaced: Vec::new(),
            rehearsal_frames: 0,
            mode: vec![0; width],
            confidence: vec![f64::NAN; width],
        }
    }

    fn needs_fallback(&self) -> bool {
        self.xyz.iter().any(|&point| !finite(point))
    }

    fn backfill(&mut self, other: Self) {
        let mut placed = false;
        for (point, alternate) in self.xyz.iter_mut().zip(other.xyz) {
            if !finite(*point) && finite(alternate) {
                *point = alternate;
                placed = true;
            }
        }
        if placed {
            self.error = self.error.into_iter().chain(other.error).reduce(f64::max);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Band {
    Short,
    Half,
    Second,
    Long,
    Extended,
}

fn band(width: usize, fps: f64) -> Band {
    let ms = 1000.0 * width as f64 / fps;
    match ms {
        ..=250.0 => Band::Short,
        ..=750.0 => Band::Half,
        ..=2000.0 => Band::Second,
        ..=15000.0 => Band::Long,
        _ => Band::Extended,
    }
}

pub(super) fn extended(width: usize, fps: f64) -> bool {
    band(width, fps) == Band::Extended
}

fn combined(mut skeleton: Prediction, base: &Prediction, fps: f64) -> Prediction {
    let n = skeleton.xyz.len();
    let mut weight = vec![0.0; n];
    if skeleton.rehearsal_frames >= 6 {
        for (i, (weight, &mode)) in weight.iter_mut().zip(&skeleton.mode).enumerate() {
            let threshold = match mode {
                geometry::DIRECT => 0.90,
                geometry::LINKED => 0.80,
                _ => continue,
            };
            let prefer_geometry = match base.error {
                Some(baseline) => skeleton.confidence[i] < threshold * baseline,
                None => skeleton.error.is_some(),
            };
            *weight = if prefer_geometry { 1.0 } else { 0.0 };
        }
    }
    let radius = (n - 1).min((0.035 * fps).round_ties_even().max(1.0) as usize);
    let normalizer = ((radius + 1) as f64).powi(2);
    let mut count = 0;
    let mut sum_weight = 0.0;
    let mut reported = (0.0, 0);
    for (i, (point, &reference)) in skeleton.xyz.iter_mut().zip(&base.xyz).enumerate() {
        let has_geometry = finite(*point);
        let has_relation = finite(reference);
        let mix = match (has_geometry, has_relation) {
            (false, false) => continue,
            (false, true) => {
                *point = reference;
                0.0
            }
            (true, false) => 1.0,
            (true, true) => {
                let value = (0..=2 * radius)
                    .map(|j| {
                        let index = (i + j).saturating_sub(radius).min(n - 1);
                        weight[index] * (radius + 1 - j.abs_diff(radius)) as f64 / normalizer
                    })
                    .sum::<f64>();
                *point = std::array::from_fn(|a| {
                    (point[a] * value + reference[a] * (1.0 - value)) as f32 as f64
                });
                value
            }
        };
        count += 1;
        sum_weight += mix;
        let error = if mix >= 0.5 {
            Some(skeleton.confidence[i])
        } else {
            base.error
        };
        if let Some(error) = error.filter(|value| value.is_finite()) {
            reported.0 += error;
            reported.1 += 1;
        }
    }
    skeleton.error = if count != 0 && sum_weight == 0.0 {
        base.error
    } else if count != 0 && sum_weight == count as f64 {
        skeleton.error
    } else {
        (reported.1 != 0).then(|| reported.0 / reported.1 as f64)
    };
    skeleton
}

/// Calculate each packet gap in input order. All arms read the original packet.
pub fn fill(packet: &Packet) -> Vec<Prediction> {
    fill_with_width(packet, action_width())
}

pub(super) fn action_width() -> usize {
    std::thread::available_parallelism().map_or(3, |n| n.get().saturating_sub(1).clamp(1, 8))
}

fn fill_with_width(packet: &Packet, width: usize) -> Vec<Prediction> {
    fill_profiled(packet, width, None)
}

pub(super) fn fill_profiled(packet: &Packet, width: usize, profile: Option<&mut Profile>) -> Vec<Prediction> {
    if packet.gaps.is_empty() {
        return Vec::new();
    }
    solve(packet, &Observed::new(packet), width, profile)
}

/// Replay the fully prepared solver on a frozen benchmark packet.
#[doc(hidden)]
pub fn fill_prepared_packet(packet: &Packet) -> Vec<Prediction> {
    solve(packet, &Observed::prepare(packet), action_width(), None)
}

pub(super) fn solve(packet: &Packet, observed: &Observed, width: usize, profile: Option<&mut Profile>) -> Vec<Prediction> {
    solve_with_uid_order(packet, observed, width, None, profile)
}

/// The frozen extended incumbent orders all source tracks by UID.
pub(super) fn uid_order<T: Ord>(uids: &[T]) -> Option<Vec<usize>> {
    if uids.is_sorted() {
        return None;
    }
    let mut columns: Vec<_> = (0..uids.len()).collect();
    columns.sort_unstable_by(|&a, &b| uids[a].cmp(&uids[b]));
    Some(columns)
}

pub(super) fn ordered_set_columns(packet: &Packet, order: &[usize]) -> Option<Vec<usize>> {
    let set: Vec<_> = order.iter().copied().filter(|&i| packet.kinds[i] == Kind::Set).collect();
    (!set.is_sorted()).then_some(set)
}

/// Coordinate-only replay of the same preparation, incumbent and bilateral press as the viewer.
#[doc(hidden)]
pub fn replay_press(
    packet: &Packet, declaration: Option<&str>, names: &[Option<&str>], uids: &[String],
    variant: long::Variant, prepared: bool, width: usize, profile: &mut Profile,
) -> Vec<Prediction> {
    let order = packet.gaps.iter().any(|gap| extended(gap.len(), packet.fps))
        .then(|| uid_order(uids)).flatten();
    let (observed, ready) = if prepared {
        let mut observed = Observed::prepare(packet);
        if let Some(columns) = order.as_ref().and_then(|order| ordered_set_columns(packet, order)) {
            observed.prepare_ordered_set(packet, columns);
        }
        observed.prepare_extended_targets(packet, order.as_deref());
        let ready = observed.prepare_long(packet, declaration, names, None);
        (observed, ready)
    } else {
        (Observed::new(packet), None)
    };
    let mut timings = std::mem::take(&mut profile.long);
    let predictions = long::press(
        packet, ready.as_ref(), declaration, names, variant, width,
        |width| solve_with_uid_order(packet, &observed, width, order.as_deref(), Some(profile)),
        Some(&mut timings),
    );
    profile.long = timings;
    predictions
}

pub(super) fn solve_with_uid_order(
    packet: &Packet, observed: &Observed, width: usize, order: Option<&[usize]>, profile: Option<&mut Profile>,
) -> Vec<Prediction> {
    solve_in_uid_order(packet, observed, width, order, false, profile)
}

pub(super) fn solve_in_uid_order(
    packet: &Packet, observed: &Observed, width: usize, order: Option<&[usize]>, whole_order: bool,
    mut profile: Option<&mut Profile>,
) -> Vec<Prediction> {
    let started = profile.is_some().then(Instant::now);
    let visible = &observed.visible;
    let relations = observed.ranks.relations(visible);
    let ordered_relations = order.map(|order| observed.ranks.relations(visible).with_uid_order(order));
    let ordered = order.filter(|_| whole_order || packet.gaps.iter().any(|&gap| long::is_long(packet, gap)))
        .and_then(|order| ordered_set_columns(packet, order));
    let selected = OnceLock::new();
    let canonical_relations = OnceLock::new();
    let kernels = astra::KernelCache::default();
    let bands: Vec<_> = packet
        .gaps
        .iter()
        .map(|gap| band(gap.len(), packet.fps))
        .collect();
    let mut geometry_results = if packet.gaps.iter().zip(&bands).any(|(gap, band)| {
        ((*band == Band::Long && !(whole_order && ordered.is_some())) || (*band == Band::Extended && ordered.is_none()))
            && packet.kinds[gap.track] == Kind::Set
    }) {
        // Rehearsal patterns and query poses use every set gap in the action.
        let on_demand;
        let set = if let Some(set) = &observed.set {
            set
        } else {
            on_demand = SetGeometry::new(packet, false).expect("set gap requires set observations");
            &on_demand
        };
        set.fill(packet, width, profile.as_deref_mut(), &observed.query_workspace).into_iter()
    } else {
        Vec::new().into_iter()
    };
    let use_ordered_set = ordered.is_some();
    let mut ordered_results = ordered.map(|columns| {
        let set = observed.ordered_set.get_or_init(|| SetGeometry::with_columns(packet, columns, false));
        set.fill(packet, width, profile.as_deref_mut(), &observed.query_workspace).into_iter()
    }).unwrap_or_default();
    let jobs: Vec<_> = packet
        .gaps
        .iter()
        .zip(bands)
        .map(|(&gap, band)| {
            let geometry = if packet.kinds[gap.track] == Kind::Set {
                let old = geometry_results.next();
                let new = ordered_results.next();
                if use_ordered_set && (whole_order || band == Band::Extended) { new } else { old }
            } else {
                None
            };
            (gap, band, geometry)
        })
        .collect();
    let predictions = measured(profile.as_deref_mut().map(|p| &mut p.targets), || {
        crate::par::par_map_at_most(&jobs, width, |(gap, band, geometry)| {
            let gap = *gap;
            let mut original = None;
            let relations = if whole_order || *band == Band::Extended {
                ordered_relations.as_ref().unwrap_or(&relations)
            } else {
                &relations
            };
            let primary = match (band, geometry) {
                (Band::Long, Some(skeleton)) => {
                    let base = original.insert(e1::fill(packet, relations, gap));
                    Some(combined(skeleton.clone(), base, packet.fps))
                }
                (Band::Extended, Some(skeleton)) => Some(skeleton.clone()),
                (Band::Extended, None) => {
                    let cached = observed.extended_targets.get(&(gap.track, gap.first, gap.stop));
                    let base = original.insert(cached.cloned().unwrap_or_else(|| e1::fill(packet, relations, gap)));
                    Some(base.clone())
                }
                (Band::Long, None) => {
                    let base = original.insert(e1::fill(packet, relations, gap));
                    Some(base.clone())
                }
                _ => None,
            };
            if primary.as_ref().is_some_and(|pred| !pred.needs_fallback()) {
                return primary.unwrap();
            }
            // No finite donor at any frame means none of the incumbent arms can contribute.
            let has_observation = visible.iter().enumerate().any(|(track, rows)| {
                track != gap.track && rows.intersects(gap.first..gap.stop)
            });
            if !has_observation {
                return primary.unwrap_or_else(|| Prediction::empty(gap.len()));
            }
            let canonical = observed.canonical.get_or_init(|| Canonical::new(packet, visible, width));
            let incumbent = selected.get_or_init(|| canonical.for_selection(&packet.selected));
            let canonical_relations = canonical_relations.get_or_init(|| canonical.ranks.relations(&canonical.visible));
            let renamed = Gap {
                track: canonical.map[gap.track],
                ..gap
            };
            let base = e1::fill(incumbent, canonical_relations, renamed);
            let mut routed = astra::fill(incumbent, &kernels, &canonical.visible, renamed, &base);
            if routed.needs_fallback() {
                routed.backfill(original.unwrap_or_else(|| e1::fill(packet, relations, gap)));
            }
            if routed.needs_fallback() {
                routed.backfill(sol::fill(incumbent, canonical_relations, renamed, &base));
            }
            if let Some(mut output) = primary {
                output.backfill(routed);
                output
            } else {
                routed
            }
        })
    });
    if let (Some(profile), Some(started)) = (profile, started) {
        profile.incumbent += started.elapsed();
    }
    predictions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_keeps_last_duplicate_and_marks_omitted_columns() {
        let packet = Packet {
            points: Arc::new(vec![[1.0; 3], [2.0; 3], [3.0; 3]]),
            frames: 1, kinds: vec![Kind::Set; 3], fps: 100.0, gaps: vec![], selected: vec![],
        };
        let (projected, map) = packet.project(&[2, 0, 2]);
        assert_eq!(map, [1, usize::MAX, 2]);
        assert_eq!(projected.points.as_slice(), &[[3.0; 3], [1.0; 3], [3.0; 3]]);
        assert_eq!(packet.project(&[]).1, [usize::MAX; 3]);
    }

    #[test]
    fn parallel_and_reordered_gaps_keep_points_and_estimates_bit_identical() {
        let frames = 330;
        let gaps = vec![
            Gap { track: 0, first: 48, stop: 98 },
            Gap { track: 0, first: 105, stop: 126 },
            Gap { track: 2, first: 27, stop: 247 },
            Gap { track: 3, first: 51, stop: 104 },
        ];
        let points = (0..frames).flat_map(|frame| {
            let gaps = &gaps;
            (0..7).map(move |track| {
                if gaps.iter().any(|g| g.track == track && (g.first..g.stop).contains(&frame))
                    || frame == 75
                    || (frame * 7 + track * 13) % 83 == 0
                {
                    return MISSING;
                }
                let drift = (frame as f64 * 0.05).sin();
                [
                    (0.006 * frame as f64 + 0.07 * track as f64) as f32 as f64,
                    (0.015 * (track * track) as f64 + 0.04 * drift) as f32 as f64,
                    (0.2 + 0.04 * (track % 3) as f64 + 0.003 * drift * track as f64) as f32 as f64,
                ]
            })
        }).collect::<Vec<_>>();
        let mut packet = Packet {
            points: Arc::new(points), frames, kinds: vec![Kind::Set; 7], fps: 100.0, gaps, selected: vec![0, 2, 3],
        };
        let serial = fill_with_width(&packet, 1);
        let parallel = fill_with_width(&packet, 4);
        let observed = Observed::prepare(&packet);
        let prepared = solve(&packet, &observed, 1, None);
        packet.gaps.reverse();
        packet.selected.reverse();
        let reversed = fill_with_width(&packet, 4);
        let prepared_reversed = solve(&packet, &observed, 4, None);
        assert!(serial.iter().all(|item| item.xyz.iter().copied().any(finite)));
        assert!(serial.iter().any(Prediction::needs_fallback));
        let compare = |a: &Prediction, b: &Prediction| {
            assert_eq!(a.xyz.len(), b.xyz.len());
            for (&left, &right) in a.xyz.iter().zip(&b.xyz) {
                assert_eq!(left.map(f64::to_bits), right.map(f64::to_bits));
            }
            assert_eq!(a.error.map(f64::to_bits), b.error.map(f64::to_bits));
            assert_eq!(a.rehearsal_frames, b.rehearsal_frames);
            assert_eq!(a.mode, b.mode);
            for (&left, &right) in a.confidence.iter().zip(&b.confidence) {
                assert_eq!(left.to_bits(), right.to_bits());
            }
        };
        for ((a, b), c) in serial.iter().zip(&parallel).zip(reversed.iter().rev()) {
            compare(a, b);
            compare(a, c);
        }
        for ((a, b), c) in serial.iter().zip(&prepared).zip(prepared_reversed.iter().rev()) {
            compare(a, b);
            compare(a, c);
        }
    }

    #[test]
    fn band_boundaries_use_native_frames_and_include_the_cutoff() {
        for (width, expected, following) in [
            (25, Band::Short, Band::Half),
            (75, Band::Half, Band::Second),
            (200, Band::Second, Band::Long),
            (1500, Band::Long, Band::Extended),
        ] {
            assert_eq!(band(width, 100.0), expected);
            assert_eq!(band(width + 1, 100.0), following);
            assert_eq!(band(width * 2, 200.0), expected);
        }
        assert_eq!(band(30, 120.0), Band::Short);
        assert_eq!(band(31, 120.0), Band::Half);
    }
}
