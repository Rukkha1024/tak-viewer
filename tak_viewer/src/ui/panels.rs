//! Shared parts of the marker lists (rows, folds, selection) and the pane of the selected marker,
//! styled after Motive 3. The playback bar is in `playback`, the curves of a graph in `graph::lanes`.

use super::theme;
use eframe::egui::{self, pos2, vec2, Rect, RichText, Sense, Ui};
use std::collections::{BTreeSet, HashSet};
use std::hash::{Hash, Hasher};
use tak_core::tak::{uid_hex, MarkerKind};
use tak_core::view_data::{GroupKind, ViewData};

// For the tests below this module.
#[cfg(test)]
use super::{
    graph::{
        self,
        float::LaneSet,
        lanes::{
            graph_keys, graphed, left_out_text, marker_lanes, merged, plate_offer, LaneCache, PlateCache,
            SpanCache, GRAPH_MAX, NAME_SEP,
        },
        Lane,
    },
    playback::{
        block_row_rect, blocks, blocks_flat, deck_is_wide, frame_at_x, heat_columns, x_of_frame,
        BlockCache, HeatCache, BAND_H, BAND_ROWS, BLOCK_MIN_W, DECK_H, SEEK_H, TIMELINE_H, WIDE_DECK_MIN,
    },
};
#[cfg(test)]
use {eframe::egui::Id, std::path::Path, tak_core::comments::Comments, tak_core::view_data::FZ_CHANNEL};

/// User action produced by a pane.
pub enum Action {
    GotoFrame(i64),
    /// GRAPH pane button "3D 위로": the graph floats over the 3D views again.
    GraphOver3d,
    /// Devices pane, a plate's "3D 위로": choose that plate for the active view (its graph
    /// floats over the 3D), or un-choose it when it is the chosen one.
    ChoosePlate(usize),
}

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(Action) = |action| match action {
    Action::GotoFrame { .. } | Action::GraphOver3d { .. } | Action::ChoosePlate { .. } => (),
};

pub fn kind_label(kind: MarkerKind) -> &'static str {
    match kind {
        MarkerKind::Template => "Marker Set",
        MarkerKind::SkeletonExtra => "Extra (Skeleton)",
        MarkerKind::OtherParent => "Extra (LabelGroup/RigidBody)",
        MarkerKind::Unlabeled => "Unlabeled",
        MarkerKind::Unknown => "Unknown Group",
    }
}

pub(crate) fn gaps_text(fill_pct: f32) -> String {
    super::labeling::coverage_text(100.0 - f64::from(fill_pct))
}

// ───────────────────────────── Labels ─────────────────────────────

#[derive(Default)]
pub struct LabelsState {
    pub(crate) list_selection: [ListSelectionState; 2],
    pub filter: String,
    pub collapsed: HashSet<usize>,
    pub scroll_to: Option<usize>,
    pub linked_pick: LinkedLabelPick,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkedLabelPick {
    pub asset: Option<tak_core::tak::Uid>,
    pub track: Option<tak_core::tak::Uid>,
}

/// The two marker lists share selected tracks, but each owns its range anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerList { Named, Unlabeled }

impl MarkerList {
    pub(crate) fn index(self) -> usize { match self { Self::Named => 0, Self::Unlabeled => 1 } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionGesture {
    Plain,
    Toggle,
    Range { additive: bool },
    All,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ListSelectionState {
    pub(crate) anchor: Option<tak_core::tak::Uid>,
    range: Option<ListRange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ListRange {
    additive: bool,
    base: Vec<tak_core::tak::Uid>,
    expected: Vec<tak_core::tak::Uid>,
}

impl ListSelectionState {
    pub(crate) fn end_range(&mut self) { self.range = None; }

    pub(crate) fn retain(&mut self, eligible: &HashSet<tak_core::tak::Uid>) {
        self.anchor = self.anchor.filter(|uid| eligible.contains(uid));
        if let Some(range) = &mut self.range {
            range.base.retain(|uid| eligible.contains(uid));
            range.expected.retain(|uid| eligible.contains(uid));
        }
    }

    /// Return shared selection in pick order, with the gesture's target last. `order` is the
    /// complete eligible list, independent of search, folds, current frame, or viewport.
    pub(crate) fn apply(
        &mut self,
        order: &[tak_core::tak::Uid],
        current: &[tak_core::tak::Uid],
        clicked: Option<tak_core::tak::Uid>,
        gesture: SelectionGesture,
    ) -> Option<Vec<tak_core::tak::Uid>> {
        if gesture == SelectionGesture::All {
            let primary = current.last().copied().filter(|uid| order.contains(uid))
                .or_else(|| order.first().copied());
            let mut selected = order.to_vec();
            if let Some(primary) = primary {
                selected.retain(|uid| *uid != primary);
                selected.push(primary);
            }
            self.anchor = primary;
            self.range = None;
            return Some(selected);
        }
        let clicked = clicked.filter(|uid| order.contains(uid))?;
        let mut selected = match gesture {
            SelectionGesture::Plain => {
                self.anchor = Some(clicked);
                self.range = None;
                vec![clicked]
            }
            SelectionGesture::Toggle => {
                self.range = None;
                let mut selected = current.to_vec();
                if selected.contains(&clicked) {
                    selected.retain(|uid| *uid != clicked);
                    if self.anchor == Some(clicked) {
                        self.anchor = selected.iter().rev().copied().find(|uid| order.contains(uid));
                    }
                } else {
                    selected.push(clicked);
                    self.anchor = Some(clicked);
                }
                selected
            }
            SelectionGesture::Range { additive } => {
                let anchor = self.anchor.filter(|uid| order.contains(uid)).unwrap_or(clicked);
                self.anchor = Some(anchor);
                let range = self.range.get_or_insert_with(|| ListRange {
                    additive, base: current.to_vec(), expected: current.to_vec(),
                });
                // An intervening 3D selection or a different gesture starts a fresh union.
                if range.additive != additive || range.expected != current {
                    *range = ListRange { additive, base: current.to_vec(), expected: current.to_vec() };
                }
                let a = order.iter().position(|uid| *uid == anchor).unwrap();
                let b = order.iter().position(|uid| *uid == clicked).unwrap();
                let mut selected = if additive { range.base.clone() } else { Vec::new() };
                for uid in &order[a.min(b)..=a.max(b)] {
                    if !selected.contains(uid) { selected.push(*uid); }
                }
                selected.retain(|uid| *uid != clicked);
                selected.push(clicked);
                range.expected = selected.clone();
                selected
            }
            SelectionGesture::All => unreachable!(),
        };
        // The input is already unique in normal use; keep stale/rebuilt snapshots harmless.
        let mut seen = HashSet::new();
        selected.retain(|uid| seen.insert(*uid));
        Some(selected)
    }
}

pub(crate) fn declared_group_id(parent: &tak_core::tak::Uid) -> usize {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    parent.hash(&mut hash);
    hash.finish() as usize | (1usize << (usize::BITS - 1))
}

/// Like `declared_group_id`, for an asset's "Extra Markers" group made only from declarations.
pub(crate) fn declared_extra_group_id(parent: &tak_core::tak::Uid) -> usize {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (parent, "extra").hash(&mut hash);
    hash.finish() as usize | (1usize << (usize::BITS - 1))
}

/// Primary groups retain identity while their first trajectory appears or disappears.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FoldKey {
    Group { title: String, kind: u8, parent: Option<tak_core::tak::Uid> },
    Declaration(usize),
}

impl FoldKey {
    pub(crate) fn group(data: &ViewData, index: usize) -> Self {
        let Some(group) = data.groups.get(index) else { return Self::Declaration(index) };
        let parent = group.asset.and_then(|i| data.take.assets.get(i)).map(|a| a.uid)
            .or_else(|| matches!(group.kind, GroupKind::OtherParent | GroupKind::LabelGroup)
                .then(|| group.members.first().and_then(|&i| data.markers.get(i)).and_then(|m| m.parent)).flatten());
        if matches!(group.kind, GroupKind::AssetTemplate | GroupKind::LabelGroup) {
            if let Some(parent) = parent { return Self::Declaration(declared_group_id(&parent)); }
        }
        Self::Group { title: group.title.clone(), kind: group.kind as u8, parent }
    }
}

pub(crate) fn fold_keys(data: &ViewData, collapsed: &HashSet<usize>) -> HashSet<FoldKey> {
    collapsed.iter().map(|&i| FoldKey::group(data, i)).collect()
}

pub(crate) fn fold_indices(data: &ViewData, folds: &HashSet<FoldKey>) -> HashSet<usize> {
    let mut collapsed = HashSet::new();
    for key in folds {
        let indices: Vec<_> = (0..data.groups.len()).filter(|&i| FoldKey::group(data, i) == *key).collect();
        if indices.is_empty() {
            if let FoldKey::Declaration(id) = key { collapsed.insert(*id); }
        } else {
            collapsed.extend(indices);
        }
    }
    collapsed
}

/// Agent choice: below 260 pt of list width, one column (v0.30.0).
pub(crate) const LABELS_TWO_COL_MIN: f32 = 260.0;

impl LabelsState {
    /// New file: Unlabeled collapsed by default (Motive default layout shows labeled only).
    pub fn reset(&mut self, data: &ViewData) {
        self.collapsed.clear();
        self.filter.clear();
        self.scroll_to = None;
        self.linked_pick = LinkedLabelPick::default();
        self.list_selection = Default::default();
        for (gi, g) in data.groups.iter().enumerate() {
            if g.kind == GroupKind::Unlabeled {
                self.collapsed.insert(gi);
            }
        }
    }
}

pub(crate) fn label_columns(width: f32) -> usize {
    if width < LABELS_TWO_COL_MIN { 1 } else { 2 }
}

/// Return index pairs in the same left-column-first order for the unified Labeling pane.
pub(crate) fn label_row_pairs(member_count: usize, columns: usize) -> Vec<(usize, Option<usize>)> {
    let height = member_count.div_ceil(columns);
    (0..height).map(|row| (row, (columns == 2 && row + height < member_count).then_some(row + height))).collect()
}

pub(crate) fn label_cell(rect: Rect, column: usize, columns: usize) -> Rect {
    let width = rect.width() / columns as f32;
    Rect::from_min_size(pos2(rect.left() + column as f32 * width, rect.top()), vec2(width, rect.height()))
}

// ───────────────────────── Selected marker ─────────────────────────

/// Keep the original group title for matching saved graphs and overlays.
pub(crate) fn group_title(group: &tak_core::view_data::Group, parent: Option<tak_core::tak::Uid>) -> String {
    if group.kind == GroupKind::OtherParent {
        parent.map_or_else(|| "Other Group".into(), |uid| format!("Other Group {}", &uid_hex(&uid)[..8]))
    } else {
        group.title.clone()
    }
}

/// Facts about the selected marker (its graph is `graph_pane`).
pub fn selected_pane(ui: &mut Ui, data: &ViewData, frame: i64, selected: &BTreeSet<usize>, primary: Option<usize>, measurement: Option<crate::ui::scene::measurement::Measurement>) -> Option<Action> {
    let Some(mi) = primary.filter(|m| *m < data.markers.len()) else {
        ui.add_space(4.0);
        ui.label(RichText::new("Pick a marker in 3D or Labeling.").color(theme::TEXT_DIM));
        return None;
    };
    let m = &data.markers[mi];
    if selected.len() > 1 {
        ui.label(RichText::new(format!("{} selected · last picked", selected.len())).color(theme::TEXT_DIM));
    }
    egui::Grid::new("sel_info").num_columns(2).spacing([10.0, 3.0]).striped(true).show(ui, |ui| {
        let row = |ui: &mut Ui, k: &str, v: String| {
            ui.label(RichText::new(k).color(theme::TEXT_DIM));
            ui.label(v);
            ui.end_row();
        };
        if let Some(value) = measurement {
            row(ui, value.name(), value.text());
        }
        ui.label(RichText::new("Name").color(theme::TEXT_DIM));
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 5.0, theme::color(m.color));
            let color = if m.present(frame) { theme::LABEL_TRACKED } else { theme::LABEL_UNTRACKED };
            ui.label(RichText::new(&m.name).strong().color(color));
        });
        ui.end_row();
        let lenient = data.take.trajectories[m.traj].lenient_membership;
        row(ui, "Kind", format!("{}{}", kind_label(m.kind), if lenient { " (from copy)" } else { "" }));
        let group = &data.groups[m.group];
        let group_name = match group.kind {
            tak_core::view_data::GroupKind::AssetExtra => group.asset
                .and_then(|index| data.take.assets.get(index))
                .map_or_else(|| "Extra Markers".to_owned(), |asset| format!("{} · Extra Markers", asset.name)),
            tak_core::view_data::GroupKind::Unknown => "Unknown Group".to_owned(),
            _ => group_title(group, m.parent),
        };
        row(ui, "Group", group_name);
        row(ui, "slot", m.slot.map_or("-".into(), |s| s.to_string()));
        row(ui, "UID", uid_hex(&m.uid));
        row(ui, "Parent UID", m.parent.map_or("-".into(), |p| uid_hex(&p)));
        if data.is_first_pose() {
            row(ui, "Points / Gaps", "Loading…".into());
            row(ui, "Gaps / Longest", "Loading…".into());
        } else {
            row(ui, "Points / Gaps", format!("{} / {}", m.n_samples, gaps_text(m.fill_pct)));
            row(ui, "Gaps / Longest", format!("{} / {} frames", m.gaps.len(), m.max_gap));
        }
        match m.position(frame) {
            Some(p) => {
                let [x, y, z] = tak_core::view_data::capture_xyz_mm([p.x, p.y, p.z]);
                row(ui, "X Y Z (mm)", format!("{x:.2}  {y:.2}  {z:.2}"));
            }
            None => row(ui, "X Y Z", "No point at this frame".into()),
        }
    });
    None
}

/// GRAPH pane button: put the graph back over the 3D views (`ui/graph/float.rs`).
pub(super) fn over_3d_button(ui: &mut Ui) -> egui::Response {
    ui.add(egui::Button::new(RichText::new("Float Graph").small()).small()).on_hover_text("Move Graph over 3D.")
}

#[cfg(test)]
#[test]
fn shown_05_partial_tracks_never_look_empty_or_complete() {
    for (present, missing) in [
        (0.0, "100%"), (5.0 / 1697.0 * 100.0, ">99%"), (0.5, ">99%"),
        (1.0, "99%"), (50.0, "50%"), (99.0, "1%"), (99.5, "<1%"), (99.9, "<1%"), (100.0, "0%"),
    ] {
        assert_eq!(gaps_text(present), missing, "{present}% present");
    }
}

#[cfg(test)]
#[test]
fn shown_05_one_point_in_a_long_take_is_still_present() {
    let present = 100.0_f32 / 30_000_000.0;
    assert_eq!(gaps_text(present), ">99%");
    assert_eq!(gaps_text(0.0), "100%");
}

#[cfg(test)]
#[test]
fn shown_05_one_missing_frame_survives_rounded_frame_counts() {
    let mut take = crate::model::views::sample_take("long.takm", &["partial", "full"]);
    // An exact presence list avoids constructing millions of samples.
    let end = 1_i64 << 24;
    take.end_frame = end;
    let data = ViewData::build_local_preview(take, 0, vec![vec![(0, end - 1)], vec![(0, end)]], false);
    assert_eq!(data.markers[0].gaps, [(end, end)]);
    assert!(data.markers[0].fill_pct < 100.0);
    assert_eq!(gaps_text(data.markers[0].fill_pct), "<1%");
    assert_eq!(gaps_text(data.markers[1].fill_pct), "0%");
}

#[cfg(test)]
mod lane_tests {
    use super::*;

    /// Letters of lanes, top to bottom.
    fn letters(lanes: &[Lane]) -> Vec<&str> {
        lanes.iter().map(|l| l.letter.as_str()).collect()
    }

    #[test]
    fn missing_forceplate_channels_never_borrow_fz_samples() {
        let mut data = crate::model::views::sample_with_plates("a.tak", &["M"]);
        data.devices.clear();
        let mut cache = PlateCache::default();
        let (lanes, _, _) = cache.get(&data, 1, 0, LaneSet::first(3));
        assert!(lanes[0].runs.is_empty() && lanes[1].runs.is_empty());
        assert!(!lanes[2].runs.is_empty());
    }

    #[test]
    fn plate_lanes_are_fx_fy_fz_first_from_channels_0_to_2_and_each_is_built_once() {
        let d = crate::model::views::sample_with_plates("a.tak", &["M"]);
        assert_eq!(plate_offer(&d, 0), LaneSet::first(6), "P1's device has six channels");
        let mut cache = PlateCache::default();
        let (lanes, gaps, _) = cache.get(&d, 7, 0, LaneSet::default());
        assert_eq!(letters(lanes), ["Fx", "Fy", "Fz"]);
        let colors: Vec<_> = lanes.iter().map(|l| l.color).collect();
        assert_eq!(colors, [theme::AXIS_X, theme::AXIS_Y, theme::AXIS_Z], "x red, y green, z blue (Fz blue now)");
        assert!(lanes.iter().all(|l| l.unit.is_empty()), "no unit: units are not verified");
        // Channel k's values: Fx = channel 0 (= frame), Fy = channel 1 (1000 + frame), Fz =
        // channel 2 with its gap.
        assert_eq!(lanes[0].runs.as_ref(), &vec![(0..10).map(|f| [f as f64, f as f64]).collect::<Vec<_>>()]);
        assert_eq!(lanes[1].runs.as_ref(), &vec![(0..10).map(|f| [f as f64, 1000.0 + f as f64]).collect::<Vec<_>>()]);
        assert_eq!(lanes[2].runs.as_ref(), &vec![vec![[0.0, 100.0], [1.0, 110.0], [2.0, 120.0], [3.0, 130.0]], (6..10).map(|f| [f as f64, 100.0 + 10.0 * f as f64]).collect::<Vec<_>>()]);
        assert_eq!(gaps, &[(4, 5)], "frames without Fz");
        // The next frames use what is kept.
        for _ in 0..5 {
            cache.get(&d, 7, 0, LaneSet::default());
        }
        assert_eq!(cache.builds, 3, "one build per lane");
        // Mx more: only Mx is built; it goes below Fz (channel order); its gap joins.
        let with_mx = LaneSet(0b001_111);
        let (lanes, gaps, _) = cache.get(&d, 7, 0, with_mx);
        assert_eq!(letters(lanes), ["Fx", "Fy", "Fz", "Mx"]);
        assert_eq!(lanes[3].runs[0][0], [0.0, 3000.0], "Mx = channel 3");
        assert_eq!(gaps, &[(4, 5), (8, 8)]);
        assert_eq!(cache.builds, 4, "the other lanes are not built again");
        // Fy away and back again: kept, not built again.
        let (lanes, _, _) = cache.get(&d, 7, 0, LaneSet(0b001_101));
        assert_eq!(letters(lanes), ["Fx", "Fz", "Mx"]);
        let (lanes, _, _) = cache.get(&d, 7, 0, with_mx);
        assert_eq!(letters(lanes), ["Fx", "Fy", "Fz", "Mx"]);
        assert_eq!(lanes[1].runs[0][0], [0.0, 1000.0]);
        let (lanes, _, _) = cache.get(&d, 7, 0, LaneSet::first(6));
        assert_eq!(letters(lanes), ["Fx", "Fy", "Fz", "Mx", "My", "Mz"]);
        assert_eq!(cache.builds, 6);
        for _ in 0..5 {
            cache.get(&d, 7, 0, LaneSet::first(6));
        }
        assert_eq!(cache.builds, 6);
        // Another plate, another file: built again (three lanes each).
        cache.get(&d, 7, 1, LaneSet::default());
        assert_eq!(cache.builds, 9, "another plate");
        cache.get(&d, 8, 1, LaneSet::default());
        assert_eq!(cache.builds, 12, "another file");
        // Values missing up to the end: one gap to the last frame.
        let s = tak_core::view_data::SignalView::prepare(&[1.0, f32::NAN, f32::NAN], 10, 12);
        assert_eq!(s.runs.as_slice(), &[vec![[10.0, 1.0]]]);
        assert_eq!(s.gaps.as_slice(), &[(11, 12)]);
        assert_eq!(merged([&[(1, 3), (8, 9)][..], &[(2, 5), (6, 6), (12, 12)][..]].into_iter()), vec![(1, 6), (8, 9), (12, 12)]);
    }

    #[test]
    fn missing_frames_of_several_markers_join_when_no_frame_is_between() {
        let last = i64::from(u32::MAX);
        let one = |list: &[(i64, i64)]| merged([list].into_iter());
        assert_eq!(one(&[(4, 5), (0, 2), (3, 3)]), [(0, 5)], "touching, in any order");
        assert_eq!(one(&[(0, 2), (4, 5)]), [(0, 2), (4, 5)], "one frame between");
        assert_eq!(one(&[(0, 9), (2, 3), (9, 9)]), [(0, 9)], "inside another");
        assert_eq!(one(&[(-4, -1), (0, 0), (last - 1, last - 1), (last, last)]), [(-4, 0), (last - 1, last)]);
        assert_eq!(one(&[(7, 7)]), [(7, 7)]);
        assert!(merged(std::iter::empty()).is_empty() && one(&[]).is_empty());
    }

    #[test]
    fn a_plate_device_with_fewer_channels_offers_fewer_lanes_and_no_device_offers_fz() {
        let mut d = crate::model::views::sample_with_plates("a.tak", &["M"]);
        assert_eq!(plate_offer(&d, 1), LaneSet::first(3), "P2's device has three channels: Fx Fy Fz, no moments");
        let wanted = LaneSet(0b001_111);
        let mut cache = PlateCache::default();
        let (lanes, _, _) = cache.get(&d, 7, 1, wanted.shown(plate_offer(&d, 1)));
        assert_eq!(letters(lanes), ["Fx", "Fy", "Fz"]);
        // A plate without its device (cannot happen with today's files): Fz from the plate.
        d.devices.clear();
        assert_eq!(plate_offer(&d, 0), LaneSet::only(FZ_CHANNEL));
        let (lanes, gaps, _) = cache.get(&d, 9, 0, wanted.shown(plate_offer(&d, 0)));
        assert_eq!(letters(lanes), ["Fz"]);
        assert_eq!((lanes[0].runs[0][0], gaps), ([0.0, 100.0], &[(4, 5)][..]));
    }
}

#[cfg(test)]
mod deck_tests;
