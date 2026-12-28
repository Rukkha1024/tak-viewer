//! Independent Labeling pane. Rows carry stable identities, not just display names.

use super::panels::{label_cell, label_columns, label_row_pairs, LinkedLabelPick, LABELS_TWO_COL_MIN};
use super::theme;
use super::action_queue::{widget_source, text_source};
use crate::model::action_source::{ActionSource, By, Via};

type Choice = (LabelingAction, ActionSource);
use crate::model::label_increment::IncrementMode;
pub use super::panels::{MarkerList, SelectionGesture};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, Ui};
use tak_core::edit::LabelKey;
use tak_core::tak::{uid_hex, Uid};

const ROW_H: f32 = 20.0;
pub(crate) const DEFAULT_SPLIT: f32 = 0.682;
const GRIP: f32 = 6.;
/// Reasons shown while the names are being reordered; nothing assigns a label then.
pub(crate) const QUICK_REORDER: &str = "순서 변경을 끝낸 뒤 모드를 바꿀 수 있어요.";
pub(crate) const LABEL_REORDER: &str = "순서 변경을 끝낸 뒤 이름을 붙일 수 있어요.";
const REORDER_TWO_COL_MIN: f32 = 360.0;

impl LabelingMode {
    pub(crate) fn toggled(self) -> Self {
        match self {
            Self::QuickLabel => Self::Select,
            Self::Select => Self::QuickLabel,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LabelingMode {
    QuickLabel,
    /// As in Motive, a plain 3D click only selects until QuickLabel is asked for.
    #[default]
    Select,
}

#[derive(Clone, Debug)]
pub struct AssetChoice {
    pub uid: Uid,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct LabelRow {
    /// Unknown memberships have no key and remain identifiable by track UID only.
    pub key: Option<LabelKey>,
    /// None means a declared label has no trajectory yet.
    pub track_uid: Option<Uid>,
    /// Eligibility for multiselect: at least one sample anywhere in this take.
    pub has_samples: bool,
    pub name: String,
    pub file_index: usize,
    pub moved: bool,
    pub color: Color32,
    pub fill_pct: f32,
    pub present: bool,
    pub selected: bool,
    pub primary: bool,
}

#[derive(Clone, Debug)]
pub struct LabelGroup {
    /// Stable within the document, including when groups share an asset.
    pub id: u64,
    /// Unknown memberships have no established asset; they appear under All only.
    pub asset_uid: Option<Uid>,
    pub order_scope: Option<String>,
    pub title: String,
    pub collapsed: bool,
    /// Ordered declared labels and existing labeled trajectories, including missing declarations.
    pub labels: Vec<LabelRow>,
}

#[derive(Clone, Debug)]
pub struct UnlabeledRow {
    pub uid: Uid,
    pub name: String,
    pub fill_pct: f32,
    pub present: bool,
    pub selected: bool,
    pub primary: bool,
}

#[derive(Clone, Debug)]
pub struct LabelingState {
    /// Owning 3D slot, used only to route clicks and keys to the correct list.
    pub view_slot: usize,
    /// View-only search; the owning view keeps it alongside the shared group folds.
    pub filter: String,
    /// The window's one mode, copied in for drawing.
    pub mode: LabelingMode,
    pub(crate) increment: IncrementMode,
    /// Columns of the named list as last drawn (`show_content`).
    pub(crate) pane_columns: std::cell::Cell<usize>,
    pub link_to_3d: bool,
    pub linked_pick: LinkedLabelPick,
    pub backward: bool,
    pub forward: bool,
    pub fragment: bool,
    pub yellow_range: Option<(i64, i64)>,
    pub spike_limit: u32,
    pub gap_limit: u32,
    pub asset_filter: Option<Uid>,
    pub assets: Vec<AssetChoice>,
    pub groups: Vec<LabelGroup>,
    pub inventory: std::collections::HashMap<LabelKey, usize>,
    pub conventional_custom: bool,
    pub saved_columns: Option<[Vec<String>; 2]>,
    pub coverage_sort: [Option<bool>; 2],
    pub unlabeled_sort: Option<bool>,
    pub definition_order: bool,
    pub unlabeled: Vec<UnlabeledRow>,
    pub armed: Option<LabelKey>,
    /// One-shot request from the caller when a label is chosen outside this pane.
    pub scroll_to: Option<LabelKey>,
    /// Existing trajectories, including extra and unlabeled markers without a LabelKey.
    pub scroll_to_track: Option<Uid>,
    pub selected_labeled_count: usize,
    /// A caller-provided reason, e.g. a read-only document or a pending edit.
    pub blocked_reason: Option<String>,
    pub sets_unread: bool,
}

impl Default for LabelingState {
    fn default() -> Self {
        Self {
            view_slot: 0,
            filter: String::new(),
            mode: LabelingMode::default(),
            increment: IncrementMode::default(),
            link_to_3d: false,
            linked_pick: LinkedLabelPick::default(),
            backward: true,
            forward: true,
            fragment: true,
            yellow_range: None,
            spike_limit: 45,
            gap_limit: 10,
            asset_filter: None,
            assets: Vec::new(),
            groups: Vec::new(),
            inventory: Default::default(),
            conventional_custom: false,
            saved_columns: None,
            coverage_sort: [None; 2],
            unlabeled_sort: None,
            pane_columns: std::cell::Cell::new(1),
            definition_order: false,
            unlabeled: Vec::new(),
            armed: None,
            scroll_to: None,
            scroll_to_track: None,
            selected_labeled_count: 0,
            blocked_reason: None,
            sets_unread: false,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Reorder {
    pub enabled: bool,
    pub file_id: usize,
    pub frame: i64,
    pub preview_menu: bool,
    pub can_reset: bool,
    pub can_add: bool,
}

#[derive(Clone, Copy)]
struct RowDrag {
    file_id: usize,
    group: u64,
    file_index: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LabelingAction {
    FrameSelected,
    SortColumn(Option<usize>),
    SortUnlabeled,
    SetReorder(bool),
    MoveLabel { group: u64, source: usize, boundary: usize },
    MoveColumn { parent: Uid, name: String, side: usize, before: Option<String> },
    UseFileOrder,
    AddOpenNames,
    SetFilter(String),
    SetMode(LabelingMode),
    SetIncrement(IncrementMode),
    SetLinkTo3d(bool),
    SetBackward(bool),
    SetForward(bool),
    SetFragment(bool),
    SetSpikeLimit(u32),
    SetGapLimit(u32),
    SetAssetFilter(Option<Uid>),
    ToggleGroup(u64),
    StepLabel {
        forward: bool,
    },
    SelectLabel {
        key: Option<LabelKey>,
        track_uid: Option<Uid>,
        additive: bool,
    },
    SelectUnlabeled {
        uid: Uid,
        additive: bool,
    },
    /// Selection only: never arms or applies a QuickLabel target.
    SelectTracks { list: MarkerList, uid: Option<Uid>, gesture: SelectionGesture },
    LabelMarker(LabelKey),
    AddAdditional { uid: Uid, anchor: egui::Pos2 },
    EditContextTrack { uid: Uid, unlabel: bool },
    Unlabel,
    RemoveMarker,
}

pub(crate) fn additional_button(
    ui: &mut Ui,
    multiple: bool,
    unread: bool,
    blocked: Option<&str>,
) -> egui::Response {
    let reason = if multiple {
        Some("이름 없는 마커를 하나만 골라 주세요.")
    } else if let Some(blocked) = blocked {
        Some(blocked)
    } else if unread {
        Some("추가 마커 세트를 읽지 못한 파일이라 넣을 수 없어요.")
    } else {
        None
    };
    let button = ui.add_enabled(reason.is_none(), egui::Button::new("Add Additional…"));
    if let Some(reason) = reason { button.on_disabled_hover_text(reason) } else { button }
}

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(LabelingAction) = |action| match action {
    LabelingAction::FrameSelected { .. } | LabelingAction::SortColumn { .. }
    | LabelingAction::SortUnlabeled { .. } | LabelingAction::SetReorder { .. }
    | LabelingAction::MoveLabel { .. } | LabelingAction::MoveColumn { .. }
    | LabelingAction::UseFileOrder { .. } | LabelingAction::AddOpenNames { .. }
    | LabelingAction::SetFilter { .. } | LabelingAction::SetMode { .. }
    | LabelingAction::SetIncrement { .. } | LabelingAction::SetLinkTo3d { .. }
    | LabelingAction::SetBackward { .. } | LabelingAction::SetForward { .. }
    | LabelingAction::SetFragment { .. } | LabelingAction::SetSpikeLimit { .. }
    | LabelingAction::SetGapLimit { .. } | LabelingAction::SetAssetFilter { .. }
    | LabelingAction::ToggleGroup { .. } | LabelingAction::StepLabel { .. }
    | LabelingAction::SelectLabel { .. } | LabelingAction::SelectUnlabeled { .. }
    | LabelingAction::SelectTracks { .. } | LabelingAction::LabelMarker { .. }
    | LabelingAction::AddAdditional { .. }
    | LabelingAction::EditContextTrack { .. } | LabelingAction::Unlabel { .. }
    | LabelingAction::RemoveMarker { .. } => (),
};

impl LabelingState {
    pub(crate) fn cycle_unlabeled_sort(&mut self) {
        self.unlabeled_sort = match self.unlabeled_sort {
            None => Some(true),
            Some(true) => Some(false),
            Some(false) => None,
        };
    }

    fn unlabeled_order(&self, needle: &str) -> Vec<usize> {
        let mut order: Vec<_> = self.unlabeled.iter().enumerate()
            .filter(|(_, row)| self.matches_row(Some(row.uid), &row.name, needle))
            .map(|(index, _)| index).collect();
        if let Some(ascending) = self.unlabeled_sort {
            order.sort_by(|&a, &b| {
                let cmp = self.unlabeled[a].fill_pct.total_cmp(&self.unlabeled[b].fill_pct);
                if ascending { cmp } else { cmp.reverse() }
            });
        }
        order
    }

    pub(crate) fn sort_column(&mut self, column: Option<usize>) {
        if let Some(col) = column {
            self.coverage_sort[col] = Some(!self.coverage_sort[col].unwrap_or(false));
        } else {
            self.coverage_sort = [None; 2];
            self.definition_order = true;
        }
    }

    pub(crate) fn shown_asset(&self) -> Option<Uid> {
        if self.link_to_3d { self.linked_pick.asset } else { self.asset_filter }
    }

    fn matches_row(&self, track: Option<Uid>, name: &str, needle: &str) -> bool {
        needle.is_empty() || name.to_lowercase().contains(needle)
            || (self.link_to_3d && track.is_some() && track == self.linked_pick.track)
    }

    /// Named rows in the order the user reads them: per asset, the left column down, then the
    /// right column down, with the drawn column count, sort and saved order. A row's column never
    /// depends on search or folds, so `hidden` only adds rows between the drawn ones.
    pub(crate) fn displayed_order(&self, hidden: bool) -> Vec<&LabelRow> {
        reading_rows(self, self.pane_columns.get(), if hidden { Layout::Full } else { Layout::Increment })
            .map(|(g, i)| &self.groups[g].labels[i]).collect()
    }

    /// Every eligible track of one list in reading order, hidden rows included (Shift, Ctrl+A).
    pub(crate) fn track_order(&self, list: MarkerList) -> Vec<Uid> {
        match list {
            MarkerList::Named => self.displayed_order(true).into_iter()
                .filter(|row| row.has_samples).filter_map(|row| row.track_uid).collect(),
            MarkerList::Unlabeled => self.unlabeled_order("").into_iter()
                .map(|i| self.unlabeled[i].uid).collect(),
        }
    }

    pub fn unlabel_reason(&self) -> Option<&str> {
        if let Some(reason) = self.blocked_reason.as_deref() {
            return Some(reason);
        }
        if !self.backward && !self.forward {
            return Some("앞이나 뒤 방향을 하나 이상 선택해 주세요.");
        }
        (self.selected_labeled_count == 0).then_some("이름이 붙은 마커를 선택해 주세요.")
    }
}

fn asset_name(asset: &AssetChoice, assets: &[AssetChoice]) -> String {
    if assets
        .iter()
        .filter(|other| other.name == asset.name)
        .count()
        > 1
    {
        format!("{} · {}", asset.name, uid_hex(&asset.uid))
    } else {
        asset.name.clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListRow {
    Group(usize),
    Labels([Option<(usize, usize)>; 2]),
}

#[cfg(test)]
fn list_rows(state: &LabelingState, count: usize) -> Vec<ListRow> {
    layout_rows(state, count, Layout::Pane)
}

#[derive(PartialEq)]
enum Layout { Pane, Reorder, Full, Increment }

// Alternating sides also define the narrow pane's single reading order.
const PAIRS: [&str; 39] = [
    "LFHD", "RBHD", "LBHD", "RFHD", "C7", "CLAV", "T10", "STRN", "RBAK", "RSHO",
    "LSHO", "RUPA", "LUPA", "RELB", "LELB", "RFRM", "LFRM", "RWRB", "LWRB", "RWRA",
    "LWRA", "RFIN", "LFIN", "RPSI", "LPSI", "RASI", "LASI", "RTHI", "LTHI", "RKNE",
    "LKNE", "RTIB", "LTIB", "RANK", "LANK", "RHEE", "LHEE", "RTOE", "LTOE",
];

fn conventional(group: &LabelGroup) -> bool {
    group.order_scope.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(crate::model::marker_order::CONVENTIONAL))
}

impl LabelingState {
    fn paired(&self, parent: Option<Uid>) -> bool {
        parent.is_some() && self.groups.iter().any(|g| g.asset_uid == parent && conventional(g))
    }

    fn position(&self, g: usize, i: usize) -> (usize, usize) {
        let group = &self.groups[g];
        let row = &group.labels[i];
        let name = row.name.as_str();
        let side = crate::model::marker_order::side(name);
        if let Some(columns) = &self.saved_columns {
            for (col, names) in columns.iter().enumerate() {
                if let Some(rank) = names.iter().position(|n| n.eq_ignore_ascii_case(name)) {
                    return (col, rank * 2 + col);
                }
            }
            return (side, usize::MAX);
        }
        let rank = if !conventional(group) { usize::MAX }
            else if self.conventional_custom && !self.definition_order { i }
            else { PAIRS.iter().position(|&n| n == name).unwrap_or(PAIRS.len()) };
        (side, rank)
    }

    fn ordered_cells(&self, parent: Uid) -> Vec<(usize, usize)> {
        let mut cells: Vec<_> = self.groups.iter().enumerate()
            .filter(|(_, group)| group.asset_uid == Some(parent))
            .flat_map(|(g, group)| (0..group.labels.len()).map(move |i| (g, i))).collect();
        cells.sort_by_cached_key(|&(g,i)| {
            let row = &self.groups[g].labels[i];
            (self.position(g,i), row.key.and_then(|k| self.inventory.get(&k).copied()).unwrap_or(row.file_index))
        });
        cells
    }

    pub(crate) fn conventional_slots(&self, parent: Uid) -> Option<Vec<i32>> {
        self.conventional_columns(parent).map(|columns| columns.concat())
    }

    /// Slots of the left and right column, top to bottom.
    pub(crate) fn conventional_columns(&self, parent: Uid) -> Option<[Vec<i32>; 2]> {
        self.paired(Some(parent)).then(|| {
            let mut columns = [Vec::new(), Vec::new()];
            for (g, i) in self.ordered_cells(parent) {
                if let Some(key) = self.groups[g].labels[i].key { columns[self.position(g,i).0].push(key.slot); }
            }
            columns
        })
    }

    pub(crate) fn move_column(&self, parent: Uid, name: &str, side: usize, before: Option<&str>) -> Option<[Vec<String>; 2]> {
        if !self.paired(Some(parent)) || before == Some(name) { return None; }
        let mut columns = self.saved_columns.clone().unwrap_or_default();
        let mut found = false;
        for (g,i) in self.ordered_cells(parent) {
            let row = &self.groups[g].labels[i];
            found |= row.name == name;
            let names = &mut columns[self.position(g,i).0];
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&row.name)) { names.push(row.name.clone()); }
        }
        if !found { return None; }
        let current = columns.clone();
        // The pointer names a destination row in the pre-drag list. Moving down
        // within a column must still land on that row after removing the source.
        let index = before.map(|anchor| columns.get(side)?.iter().position(|n| n.eq_ignore_ascii_case(anchor)));
        for names in &mut columns { names.retain(|n| !n.eq_ignore_ascii_case(name)); }
        let target = columns.get_mut(side)?;
        let index = index.unwrap_or(Some(target.len()))?.min(target.len());
        target.insert(index, name.to_owned());
        (columns != current).then_some(columns)
    }
}

fn layout_rows(state: &LabelingState, count: usize, layout: Layout) -> Vec<ListRow> {
    let mut rows = Vec::new();
    let reorder = layout == Layout::Reorder;
    let full = layout == Layout::Full;
    let needle = if full { String::new() } else { state.filter.trim().to_lowercase() };
    let mut groups: Vec<_> = state.groups.iter().enumerate().collect();
    groups.sort_by_key(|(_, g)| state.assets.iter().position(|a| Some(a.uid) == g.asset_uid).unwrap_or(usize::MAX));
    let mut groups = groups.into_iter().peekable();
    while let Some((gi, group)) = groups.next() {
        if !full && state
            .shown_asset()
            .is_some_and(|asset| Some(asset) != group.asset_uid)
        {
            continue;
        }
        let fixed = state.paired(group.asset_uid);
        let mut labels = Vec::new();
        let mut part = Some((gi, group));
        while let Some((index, scope)) = part {
            let mut ranks: Vec<_> = scope.labels.iter()
                .map(|r| r.key.and_then(|k| state.inventory.get(&k).copied()).unwrap_or(usize::MAX)).collect();
            // A saved drag order permutes the rows within this scope's inventory slots.
            if reorder || !state.definition_order {
                ranks.sort_unstable();
            }
            labels.extend(ranks.into_iter().enumerate().map(|(i, rank)| (rank, (index, i))));
            part = groups.next_if(|(_, g)| (!reorder || fixed) && group.asset_uid.is_some() && g.asset_uid == group.asset_uid);
        }
        labels.sort_by_key(|entry| entry.0);
        if fixed {
            labels.sort_by_cached_key(|&(_, (g, i))| (state.position(g,i).1, state.groups[g].labels[i].file_index));
        }
        let labels: Vec<_> = labels.into_iter().map(|(_, cell)| cell).filter(|&(g, i)| {
            let row = &state.groups[g].labels[i];
            state.matches_row(row.track_uid, &row.name, &needle)
        }).collect();
        if !needle.is_empty() && labels.is_empty() {
            continue;
        }
        rows.push(ListRow::Group(gi));
        if !full && group.collapsed && needle.is_empty() {
            continue;
        }
        if reorder && !fixed {
            for (left, right) in label_row_pairs(labels.len(), count) {
                rows.push(ListRow::Labels([Some(labels[left]), right.map(|i| labels[i])]));
            }
            continue;
        }
        let mut columns = [Vec::new(), Vec::new()];
        for (g, i) in labels {
            // live2 §1. Initial R affects display only.
            let name = state.groups[g].labels[i].name.as_str();
            let right = (count == 2 || reorder && fixed) && if fixed {
                state.position(g,i).0 == 1
            } else { name.starts_with('R') };
            columns[usize::from(right)].push((g, i));
        }
        for (column, sort) in columns.iter_mut().zip(state.coverage_sort) {
            if let Some(ascending) = sort {
                column.sort_by(|&(g, i), &(h, j)| {
                    let cmp = state.groups[g].labels[i].fill_pct.total_cmp(&state.groups[h].labels[j].fill_pct);
                    if ascending { cmp } else { cmp.reverse() }
                });
            }
        }
        if matches!(layout, Layout::Increment | Layout::Full) {
            // Live3 §9. Finish each displayed column before crossing to the next.
            rows.extend(columns.into_iter().flatten().map(|cell| ListRow::Labels([Some(cell), None])));
            continue;
        }
        for i in 0..columns[0].len().max(columns[1].len()) + usize::from(reorder && fixed) {
            rows.push(ListRow::Labels([columns[0].get(i).copied(), columns[1].get(i).copied()]));
        }
    }
    rows
}

pub(crate) fn visible_labels(state: &LabelingState) -> Vec<LabelKey> {
    ordered_labels(state, 1)
}

pub(crate) fn ordered_labels(state: &LabelingState, columns: usize) -> Vec<LabelKey> {
    reading_rows(state, columns, Layout::Increment)
        .filter_map(|(group, index)| state.groups[group].labels[index].key).collect()
}

fn reading_rows(state: &LabelingState, columns: usize, layout: Layout) -> impl Iterator<Item = (usize, usize)> {
    layout_rows(state, columns, layout).into_iter().filter_map(|row| match row {
        ListRow::Labels([cell, _]) => cell,
        ListRow::Group(_) => None,
    })
}

fn label_scroll_offset(rows: &[ListRow], state: &LabelingState, pitch: f32) -> Option<f32> {
    if state.scroll_to.is_none() && state.scroll_to_track.is_none() { return None; }
    rows.iter().position(|row| match *row {
        ListRow::Labels(cells) => cells.into_iter().flatten().any(|(group, i)| {
            let row = &state.groups[group].labels[i];
            state.scroll_to.is_some_and(|key| row.key == Some(key))
                || state.scroll_to_track.is_some_and(|uid| row.track_uid == Some(uid))
        }),
        ListRow::Group(_) => false,
    }).map(|index| ((index as f32 - 3.0) * pitch).max(0.0))
}

pub(super) fn coverage_text(fill_pct: f64) -> String {
    if fill_pct.is_nan() {
        "Loading…".into()
    } else if fill_pct > 0.0 && fill_pct <= 0.5 {
        "<1%".into()
    } else if fill_pct >= 99.5 && fill_pct < 100.0 {
        ">99%".into()
    } else {
        format!("{fill_pct:.0}%")
    }
}

fn context_track_action(row: &LabelRow, unlabel: bool) -> LabelingAction {
    if let Some(uid) = row.track_uid.filter(|_| !row.selected) {
        LabelingAction::EditContextTrack { uid, unlabel }
    } else if unlabel {
        LabelingAction::Unlabel
    } else {
        LabelingAction::RemoveMarker
    }
}

fn paint_row(
    ui: &Ui,
    rect: Rect,
    name: &str,
    fill_pct: f32,
    present: bool,
    dot: Color32,
    selected: bool,
    primary: bool,
    armed: bool,
    hover: bool,
    alternate: bool,
    moved: Option<bool>,
) {
    let p = ui.painter();
    let bg = if primary {
        theme::SELECT_PRIMARY.gamma_multiply(0.28)
    } else if selected {
        theme::SELECT_SECONDARY.gamma_multiply(0.22)
    } else if hover {
        Color32::from_rgb(0x3a, 0x3a, 0x3a)
    } else if alternate {
        theme::ROW_ALT
    } else {
        theme::PANEL_BG
    };
    p.rect_filled(rect, 0.0, bg);
    if armed {
        p.rect_stroke(rect.shrink(0.5), 0.0, Stroke::new(1.0, theme::ACCENT));
    }
    let grip_width = if moved.is_some() { 16.0 } else { 0.0 };
    if moved.is_some() {
        for x in [8.0, 11.0] {
            for y in [-4.0, 0.0, 4.0] {
                p.circle_filled(pos2(rect.left() + x, rect.center().y + y), 0.85, theme::TEXT_DIM);
            }
        }
    }
    p.circle_filled(pos2(rect.left() + 12.0 + grip_width, rect.center().y), 4.0, dot);
    let color = if present {
        theme::LABEL_TRACKED
    } else {
        theme::LABEL_ABSENT
    };
    let percent = p.layout_no_wrap(coverage_text(f64::from(fill_pct)), FontId::proportional(12.5), theme::TEXT);
    let left = rect.left() + 24.0 + grip_width;
    let percent_r = rect.right() - 8.0;
    let percent_left = percent_r - 44.0_f32.max(percent.size().x + 6.0);
    let mut name_right = percent_left;
    if moved == Some(true) {
        let badge = p.layout_no_wrap("Moved".into(), FontId::proportional(10.0), theme::ACCENT);
        name_right -= badge.size().x + 5.0;
        p.galley(pos2(percent_left - badge.size().x, rect.center().y - badge.size().y * 0.5), badge, theme::ACCENT);
    }
    let name_width = (name_right - left).max(0.0);
    let job = egui::text::LayoutJob::simple_singleline(name.to_owned(), FontId::proportional(13.0), color);
    let name = p.layout_job(theme::one_line(job, name_width));
    let clip = Rect::from_min_size(pos2(left, rect.top()), vec2(name_width, rect.height()))
        .intersect(rect);
    p.with_clip_rect(clip).galley(
        pos2(left, rect.center().y - name.size().y * 0.5),
        name,
        color,
    );
    p.galley(
        pos2(
            percent_r - percent.size().x,
            rect.center().y - percent.size().y * 0.5,
        ),
        percent,
        theme::TEXT,
    );
}

fn draw_headers(ui: &Ui, rect: Rect, count: usize, reorder: bool, action: &mut Option<Choice>) {
    let p = ui.painter();
    for col in 0..count {
        let r = label_cell(rect, col, count);
        if !reorder {
            let resp = ui.interact(r, ui.make_persistent_id(("label_sort", col)), Sense::click());
            if resp.clicked() {
                let pct = resp.interact_pointer_pos().is_some_and(|pos| pos.x >= r.right() - 40.0);
                *action = Some((LabelingAction::SortColumn(pct.then_some(col)), widget_source(&resp, Via::List)));
            }
        }
        p.text(
            pos2(r.left() + if reorder { 40.0 } else { 24.0 }, r.center().y),
            Align2::LEFT_CENTER,
            "Label",
            FontId::proportional(12.5),
            theme::ACCENT,
        );
        p.text(
            pos2(r.right() - 8.0, r.center().y),
            Align2::RIGHT_CENTER,
            "%",
            FontId::proportional(12.5),
            theme::TEXT_DIM,
        );
    }
    if count == 2 {
        p.line_segment(
            [
                pos2(rect.center().x, rect.top()),
                pos2(rect.center().x, rect.bottom()),
            ],
            Stroke::new(1.0, theme::GRAPH_SEP),
        );
    }
}

fn modifier_gesture(modifiers: egui::Modifiers) -> Option<SelectionGesture> {
    let additive = modifiers.ctrl || modifiers.command;
    if modifiers.shift { Some(SelectionGesture::Range { additive }) }
    else if additive { Some(SelectionGesture::Toggle) }
    else if modifiers.any() { Some(SelectionGesture::Plain) }
    else { None }
}

#[derive(Clone)]
struct ColumnDrag {
    file_id: usize,
    parent: Uid,
    name: String,
}

fn column_target(ui: &Ui, resp: &egui::Response, file_id: usize, parent: Uid, side: usize, name: Option<&str>) -> Option<LabelingAction> {
    if let Some(name) = name {
        if resp.drag_started_by(egui::PointerButton::Primary) {
            egui::DragAndDrop::set_payload(ui.ctx(), ColumnDrag { file_id, parent, name: name.into() });
        }
        if resp.hovered() { ui.ctx().set_cursor_icon(egui::CursorIcon::Grab); }
    }
    let source = resp.dnd_hover_payload::<ColumnDrag>()?;
    if source.file_id != file_id || source.parent != parent || name == Some(&source.name) { return None; }
    ui.painter().line_segment([resp.rect.left_top(), resp.rect.right_top()], Stroke::new(2.0, theme::ACCENT));
    let source = resp.dnd_release_payload::<ColumnDrag>()?;
    Some(LabelingAction::MoveColumn { parent, name: source.name.clone(), side, before: name.map(str::to_owned) })
}

fn reorder_target(ui: &Ui, resp: &egui::Response, row: RowDrag, index: usize) -> Option<LabelingAction> {
    if resp.drag_started_by(egui::PointerButton::Primary) {
        egui::DragAndDrop::set_payload(ui.ctx(), row);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    let source = resp.dnd_hover_payload::<RowDrag>()?;
    if source.file_id != row.file_id || source.group != row.group || source.file_index == row.file_index {
        return None;
    }
    let pointer = ui.input(|i| i.pointer.interact_pos())?;
    let after = pointer.y >= resp.rect.center().y;
    let y = if after { resp.rect.bottom() } else { resp.rect.top() };
    ui.painter().line_segment(
        [pos2(resp.rect.left(), y), pos2(resp.rect.right(), y)],
        Stroke::new(2.0, theme::ACCENT),
    );
    if !ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary)) {
        return None;
    }
    let source = resp.dnd_release_payload::<RowDrag>()?;
    Some(LabelingAction::MoveLabel {
        group: row.group,
        source: source.file_index,
        boundary: index + usize::from(after),
    })
}

fn order_menu(ui: &mut Ui, rect: Rect, reorder: Reorder, action: &mut Option<Choice>) {
    let popup_id = ui.make_persistent_id("labeling_order_options");
    let response = ui.interact(rect, ui.make_persistent_id("order_options_button"), Sense::click());
    if reorder.preview_menu {
        ui.memory_mut(|memory| memory.open_popup(popup_id));
    } else if response.clicked() {
        ui.memory_mut(|memory| memory.toggle_popup(popup_id));
    }
    let open = ui.memory(|memory| memory.is_popup_open(popup_id));
    let fill = if open { theme::PICKED_ROW } else { ui.style().interact(&response).weak_bg_fill };
    ui.painter().rect_filled(response.rect, 2.0, fill);
    let mut anchor = response.clone();
    anchor.rect = Rect::from_min_max(
        pos2(response.rect.right() - 200.0, response.rect.bottom() + 12.0),
        pos2(response.rect.right(), response.rect.bottom() + 12.0),
    );
    egui::popup::popup_below_widget(
        ui, popup_id, &anchor, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
            for (enabled, label, reason, next) in [
                (reorder.can_reset, "Use file order", "이미 파일 순서예요.", LabelingAction::UseFileOrder),
                (reorder.can_add, "Add names from open files", "열린 파일에 추가할 마커 이름이 없어요.", LabelingAction::AddOpenNames),
            ] {
                let item = ui.add_enabled(enabled, egui::Button::new(RichText::new(label).size(12.0))
                    .frame(false).min_size(vec2(0.0, 20.0)));
                if item.clicked() {
                    *action = Some((next, widget_source(&item, Via::Menu)));
                    ui.memory_mut(|memory| memory.close_popup());
                }
                item.on_disabled_hover_text(reason);
            }
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Order options"));
    let center = response.rect.center();
    let at = |x, y| center + vec2(x, y);
    let stroke = Stroke::new(1.3_f32, theme::TEXT);
    let painter = ui.painter();
    for y in [-4.0, 0.0, 4.0] {
        painter.line_segment([at(-7.0, y), at(0.0, y)], stroke);
    }
    painter.line_segment([at(4.0, -5.0), at(4.0, 5.0)], stroke);
    painter.add(egui::Shape::line(vec![at(1.0, 2.0), at(4.0, 5.0), at(7.0, 2.0)], stroke));
    if !open { response.on_hover_text("Order options"); }
}

fn asset_picker(ui: &mut Ui, state: &LabelingState, width: f32, action: &mut Option<Choice>) {
    let selected = state.shown_asset()
        .and_then(|id| state.assets.iter().find(|asset| asset.uid == id))
        .map(|asset| asset_name(asset, &state.assets))
        .unwrap_or_else(|| "All".to_owned());
    let response = ui.add_enabled_ui(!state.link_to_3d, |ui| {
        egui::ComboBox::from_id_salt("labeling_asset")
            .selected_text(RichText::new(&selected).size(12.0))
            .width(width)
            .truncate()
            .show_ui(ui, |ui| {
                let response = ui.selectable_label(state.asset_filter.is_none(), "All");
                if response.clicked() {
                    *action = Some((LabelingAction::SetAssetFilter(None), widget_source(&response, Via::Menu)));
                }
                for asset in &state.assets {
                    let response = ui.selectable_label(state.asset_filter == Some(asset.uid), asset_name(asset, &state.assets));
                    if response.clicked() {
                        *action = Some((LabelingAction::SetAssetFilter(Some(asset.uid)), widget_source(&response, Via::Menu)));
                    }
                }
            })
    }).inner.response;
    response.on_hover_text(selected).on_disabled_hover_text("3D 선택에 맞춰 표시하고 있어요.");
}

fn search(ui: &mut Ui, state: &LabelingState, width: f32, action: &mut Option<Choice>) {
    let mut filter = state.filter.clone();
    let response = ui.add_sized([width, 24.0], egui::TextEdit::singleline(&mut filter)
        .id(ui.make_persistent_id("labeling_search"))
        .font(FontId::proportional(12.0))
        .hint_text("Search")
        .min_size(vec2(0.0, 24.0))
        .margin(egui::Margin { left: 26.0, right: 6.0, top: 4.0, bottom: 4.0 }));
    // egui 0.29 returns the text rect, inside the field's 26 pt leading margin.
    let center = pos2(response.rect.left() - 13.0, response.rect.center().y - 1.0);
    let stroke = Stroke::new(1.0_f32, theme::TEXT_DIM);
    ui.painter().circle_stroke(center, 2.5, stroke);
    ui.painter().line_segment([center + vec2(2.0, 2.0), center + vec2(4.0, 4.0)], stroke);
    if response.lost_focus() {
        crate::ui::action_queue::ui_action_from(ui.ctx(), crate::ui::action_queue::text_source(&response), "search", "Committed marker search", ||
            serde_json::json!({"query": filter}));
    }
    if response.changed() {
        *action = Some((LabelingAction::SetFilter(filter), text_source(&response)));
    }
}

const RANGE_TITLE: &str = "Range (mm / frame)";
const DIM_BOX: Color32 = Color32::from_gray(0x28);

fn range_options(ui: &mut Ui, state: &LabelingState, scale: f32, action: &mut Option<Choice>) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.), Sense::hover());
    let font = FontId::proportional(11. * scale);
    let title = |text: &str, color| {
        ui.painter().text(row.left_center(), Align2::LEFT_CENTER, text, font.clone(), color);
    };
    if let Some((a, b)) = state.yellow_range {
        title(&format!("Only {a}–{b}"), theme::RANGE);
    } else {
        title(RANGE_TITLE, theme::TEXT);
    }

    // Keep box positions independent of the font. Allow wide glyphs to use the label padding.
    let box_size = vec2(26. * scale, 20.);
    let item = |offset: f32, label_width: f32, name: &str| {
        let left = row.right() - offset * scale;
        let rect = Rect::from_min_size(pos2(left, row.top() + 1.), box_size);
        let measured = ui.painter().layout_no_wrap(name.into(), font.clone(), theme::TEXT).size().x;
        (left - ((4. + label_width) * scale).max(measured + 1.), rect)
    };
    let (all_x, check) = item(26., 13., "All");
    let gap = item(77., 44., "Max Gap");
    let spike = item(159., 52., "Max Spike");
    let enabled = state.yellow_range.is_none();
    let editable = enabled && state.fragment;
    for (name, (x, rect), mut value, update) in [
        ("Max Spike", spike, state.spike_limit, LabelingAction::SetSpikeLimit as fn(u32) -> _),
        ("Max Gap", gap, state.gap_limit, LabelingAction::SetGapLimit),
    ] {
        let color = if editable { theme::TEXT } else { theme::TEXT_DIM };
        ui.painter().text(pos2(x, row.center().y), Align2::LEFT_CENTER, name, font.clone(), color);
        if !editable {
            ui.painter().rect_filled(rect, 2., DIM_BOX);
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, value, font.clone(), color);
            continue;
        }
        let mut field = ui.new_child(egui::UiBuilder::new().id_salt(name).max_rect(rect)
            .layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)));
        field.spacing_mut().interact_size = rect.size();
        field.spacing_mut().button_padding = egui::Vec2::ZERO;
        field.style_mut().text_styles.insert(egui::TextStyle::Button, font.clone());
        field.style_mut().drag_value_text_style = egui::TextStyle::Button;
        field.visuals_mut().extreme_bg_color = ui.visuals().widgets.inactive.weak_bg_fill;
        let response = field.add(egui::DragValue::new(&mut value));
        if response.changed() {
            *action = Some((update(value), if response.dragged() { widget_source(&response, Via::Panel) } else { text_source(&response) }));
        }
        if name == "Max Spike" {
            response.on_hover_text("화면에 표시하는 거리 기준이에요. 파일의 단위는 확인되지 않았어요.");
        }
    }

    let color = if enabled { theme::TEXT } else { theme::TEXT_DIM };
    let target = Rect::from_min_max(pos2(all_x, check.top()), check.max);
    let mut toggle = ui.new_child(egui::UiBuilder::new().id_salt("range_all").max_rect(target));
    if !enabled { toggle.disable(); }
    let mut response = toggle.interact(target, toggle.id(), Sense::click());
    let mut checked = !state.fragment;
    if response.clicked() {
        checked = !checked;
        response.mark_changed();
        *action = Some((LabelingAction::SetFragment(!checked), widget_source(&response, Via::Button)));
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, toggle.is_enabled(), checked, "All"));
    ui.painter().text(target.left_center(), Align2::LEFT_CENTER, "All", font, color);
    let visuals = ui.style().interact(&response);
    ui.painter().rect_filled(check, 2., if enabled { visuals.weak_bg_fill } else { DIM_BOX });
    if response.has_focus() {
        ui.painter().rect_stroke(check, 2., Stroke::new(1.0_f32, theme::ACCENT));
    }
    if checked {
        let c = check.center();
        ui.painter().add(egui::Shape::line(vec![
            c + vec2(-4., 0.), c + vec2(-1., 3.), c + vec2(4., -3.),
        ], Stroke::new(1.5_f32, color)));
    }
}

fn controls(ui: &mut Ui, state: &LabelingState, reorder: Reorder, action: &mut Option<Choice>) {
    // A 365 pt panel leaves 353 pt after the dock margins.
    let scale = ui.available_width().clamp(203., 353.) / 353.;
    let size = 11. * scale;
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::hover());
    // The same side space around every word, whatever font the computer has.
    let text = |name: &str| ui.painter().layout_no_wrap(name.into(), FontId::proportional(size), theme::TEXT).size().x;
    let words = [text("QuickLabel  Q"), text("Unlabel  Shift+D"), text("Increment"),
        text("Reorder: Off").max(text("Reorder: On"))];
    let arrow_width = 20. * scale;
    let spare = 353. * scale - 2. * arrow_width - 5. * 4. * scale - words.iter().sum::<f32>();
    let [quick_width, unlabel_width, increment_width, reorder_width] =
        words.map(|word| (word + spare.max(0.) / 4.).floor().max(word));
    let between = 4. * scale + spare.min(0.) / 5.;
    let mut x = row.left();
    let mut slot = |width: f32, name: &str| {
        let rect = Rect::from_min_size(pos2(x, row.top()), vec2(width, 24.));
        x += width + between;
        let mut cell = ui.new_child(egui::UiBuilder::new().max_rect(rect)
            .layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)));
        cell.spacing_mut().button_padding.x = 0.;
        let button = egui::Button::new(RichText::new(name).size(size)).wrap_mode(egui::TextWrapMode::Extend);
        (cell, button)
    };
    let (mut quick, button) = slot(quick_width, "QuickLabel  Q");
    let active = !reorder.enabled && state.mode == LabelingMode::QuickLabel;
    let response = quick.add_enabled(!reorder.enabled, button.selected(active))
        .on_disabled_hover_text(QUICK_REORDER);
    if response.clicked() {
        *action = Some((LabelingAction::SetMode(state.mode.toggled()), widget_source(&response, Via::Button)));
    }
    let why = if reorder.enabled {
        Some("순서 변경을 끝낸 뒤 라벨을 지울 수 있어요.")
    } else {
        state.unlabel_reason()
    };
    let (mut unlabel, button) = slot(unlabel_width, "Unlabel  Shift+D");
    let response = unlabel.add_enabled(why.is_none(), button);
    if let Some(why) = why {
        response.on_disabled_hover_text(why);
    } else if response.clicked() {
        *action = Some((LabelingAction::Unlabel, widget_source(&response, Via::Button)));
    }
    for (arrow, on, tip, change) in [
        ("←", state.backward, "Apply label backwards", LabelingAction::SetBackward(!state.backward)),
        ("→", state.forward, "Apply label forwards", LabelingAction::SetForward(!state.forward)),
    ] {
        let (mut cell, button) = slot(arrow_width, arrow);
        let response = cell.add_enabled(!reorder.enabled, button.selected(on)).on_hover_text(tip);
        if response.clicked() {
            *action = Some((change, widget_source(&response, Via::Button)));
        }
    }
    let (mut increment, button) = slot(increment_width, "Increment");
    if reorder.enabled { increment.disable(); }
    egui::menu::menu_custom_button(&mut increment, button, |ui| {
        for (mode, title) in [
            (IncrementMode::Stay, "Do not increment after labeling"),
            (IncrementMode::Next, "Go to next label"),
            (IncrementMode::NextMissing, "Go to next unlabeled marker"),
        ] {
            let response = ui.radio(state.increment == mode, title);
            if response.clicked() {
                *action = Some((LabelingAction::SetIncrement(mode), widget_source(&response, Via::Menu)));
                ui.close_menu();
            }
        }
    });
    let (mut order, button) = slot(reorder_width, if reorder.enabled { "Reorder: On" } else { "Reorder: Off" });
    let button = if reorder.enabled { button.fill(theme::PICKED_ROW) } else { button };
    let response = order.add(button);
    if response.clicked() {
        *action = Some((LabelingAction::SetReorder(!reorder.enabled), widget_source(&response, Via::Button)));
    }
    if !reorder.enabled {
        range_options(ui, state, scale, action);
    }
}

fn labeling_header(ui: &mut Ui, state: &LabelingState, reorder: Reorder, action: &mut Option<Choice>) {
    ui.horizontal(|ui| {
        let total: usize = state.groups.iter().map(|group| group.labels.len()).sum();
        let present = state.groups.iter().flat_map(|group| &group.labels)
            .filter(|row| row.track_uid.is_some() && row.present).count();
        let heading = ui.label(RichText::new("Labeled").family(theme::title_family(ui.ctx())).size(14.0));
        crate::ui::key_focus::region(ui, heading.rect, crate::ui::key_focus::Target::Blocked);
        let coverage = format!("{present} / {total} at frame {}", reorder.frame);
        ui.label(RichText::new(coverage).color(theme::TEXT_DIM).size(11.0));
    });
    let row_height = ui.spacing().interact_size.y;
    ui.spacing_mut().interact_size.y = 24.0;
    ui.horizontal_wrapped(|ui| {
        let width = ui.available_width();
        let gap = (width * (17.0 / 479.0)).clamp(8.0, 17.0);
        let search_width = (width * (182.0 / 479.0)).clamp(60.0, 182.0);
        ui.label(RichText::new("Selected").size(12.0).color(theme::TEXT_DIM));
        let left = ui.available_width() - search_width - 24.0 - gap - 8.0;
        asset_picker(ui, state, left.clamp(28.0, 96.0), action);
        if !reorder.enabled {
            let mut link = state.link_to_3d;
            let response = ui.checkbox(&mut link, "Link to 3D Selection");
            if response.changed() {
                *action = Some((LabelingAction::SetLinkTo3d(link), widget_source(&response, Via::Button)));
            }
            return;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let (slot, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
            order_menu(ui, slot, reorder, action);
            ui.add_space(gap);
            search(ui, state, search_width.min(ui.available_width()), action);
        });
    });
    ui.spacing_mut().interact_size.y = row_height;
    if !reorder.enabled && !state.filter.is_empty() {
        search(ui, state, ui.available_width(), action);
    }
}

fn group_title<'a>(state: &LabelingState, group: &'a LabelGroup) -> &'a str {
    let scope = group.order_scope.as_deref().unwrap_or_default();
    let mut title = group.title.as_str();
    if state.assets.len() == 1 && (scope == "extra" || scope.starts_with("set:")) {
        let asset = &state.assets[0];
        if group.asset_uid == Some(asset.uid) {
            title = title.strip_prefix(&asset.name)
                .and_then(|rest| rest.strip_prefix(" · "))
                .unwrap_or(title);
        }
    }
    if scope.starts_with("set:") {
        if let Some((name, count)) = title.rsplit_once(" (") {
            if let Some(count) = count.strip_suffix(')') {
                if !count.is_empty() && count.bytes().all(|c| c.is_ascii_digit()) {
                    return name;
                }
            }
        }
    }
    title
}

fn group_header(ui: &Ui, rect: Rect, title: &str, total: usize, collapsed: bool) {
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, theme::HEADER_BG);
    let center = pos2(rect.left() + 10.0, rect.center().y);
    let chevron = if collapsed {
        [vec2(-1.0, -2.5), vec2(1.5, 0.0), vec2(-1.0, 2.5)]
    } else {
        [vec2(-2.5, -1.0), vec2(0.0, 1.5), vec2(2.5, -1.0)]
    };
    painter.add(egui::Shape::line(chevron.map(|p| center + p).to_vec(), Stroke::new(1.0_f32, theme::TEXT_DIM)));
    let total = painter.text(
        pos2(rect.right() - 8.0, center.y), Align2::RIGHT_CENTER,
        total, FontId::proportional(11.0), theme::TEXT_DIM,
    );
    painter.with_clip_rect(Rect::from_min_max(rect.min, pos2(total.left() - 6.0, rect.bottom())))
        .text(pos2(rect.left() + 24.0, center.y), Align2::LEFT_CENTER,
            title, FontId::proportional(12.0), theme::TEXT);
}

fn list_heights(available: f32, split: f32) -> (f32, f32) {
    let minimum = 4. * ROW_H;
    let total = available.max(2. * minimum);
    let named = (total * split).round().clamp(minimum, total - minimum);
    (named, total - named)
}

#[cfg(test)]
pub(crate) fn show(ui: &mut Ui, state: &LabelingState, reorder: Reorder) -> Option<LabelingAction> {
    let mut split = DEFAULT_SPLIT;
    show_with_split(ui, state, reorder, &mut split).map(|(action, _)| action)
}

pub(crate) fn show_with_split(ui: &mut Ui, state: &LabelingState, reorder: Reorder, split: &mut f32) -> Option<Choice> {
    let pane_width = ui.available_width();
    egui::Frame::none().inner_margin(egui::Margin { bottom: 6., ..Default::default() })
        .show(ui, |ui| show_content(ui, state, reorder, pane_width, split)).inner
}

fn show_content(ui: &mut Ui, state: &LabelingState, reorder: Reorder, pane_width: f32, split: &mut f32) -> Option<Choice> {
    let mut action = None;
    let panel_height = ui.available_height();
    let pane = crate::model::action_source::Scroll::Labeling.restore(ui.ctx(), egui::ScrollArea::vertical())
        .id_salt("labeling_pane")
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let panel_top = ui.cursor().min.y;
            controls(ui, state, reorder, &mut action);
            let inset = ((pane_width - LABELS_TWO_COL_MIN) * 0.5).clamp(0., 16.);
            let area = ui.available_rect_before_wrap().shrink2(vec2(inset, 0.));
            let parent = ui;
            let mut body = parent.new_child(egui::UiBuilder::new().max_rect(area));
            let ui = &mut body;
            labeling_header(ui, state, reorder, &mut action);
            ui.spacing_mut().item_spacing.y = 0.;
            let width = ui.available_width();
            let count = if reorder.enabled && pane_width < REORDER_TWO_COL_MIN { 1 } else { label_columns(width) };
            state.pane_columns.set(count);
            let (header, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
            let rows = layout_rows(state, count, if reorder.enabled { Layout::Reorder } else { Layout::Pane });
            // Both viewports retain their full height even when empty.
            let needle = state.filter.trim().to_lowercase();
            let unlabeled: Vec<_> = if reorder.enabled {
                Vec::new()
            } else {
                state.unlabeled_order(&needle)
            };
            let pitch = ROW_H;
            let free_rows = unlabeled.len().div_ceil(2);
            let available = panel_height - (ui.cursor().min.y - panel_top);
            let (height, unlabeled_height) = if reorder.enabled {
                ((available - 24. - ROW_H).max(4. * pitch), 0.)
            } else {
                list_heights(available - ROW_H - GRIP, *split)
            };
            let mut label_scroll = egui::ScrollArea::vertical()
                .id_salt("labeling_labels")
                .max_height(height)
                .auto_shrink([false, false]);
            if let Some(offset) = label_scroll_offset(&rows, state, pitch) {
                label_scroll = label_scroll.vertical_scroll_offset(offset);
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            let label_scroll = crate::model::action_source::Scroll::Named.restore(ui.ctx(), label_scroll);
            let list = label_scroll.show_rows(ui, ROW_H, rows.len(), |ui, visible| {
                let first = visible.start;
                for (offset, row) in rows[visible].iter().enumerate() {
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
                    match *row {
                        ListRow::Group(gi) => {
                            let group = &state.groups[gi];
                            let resp = ui.interact(
                                rect,
                                ui.make_persistent_id(("group", group.id)),
                                Sense::click(),
                            );
                            let total = if reorder.enabled && !state.paired(group.asset_uid) || group.asset_uid.is_none() { group.labels.len() } else {
                                state.groups.iter().filter(|g| g.asset_uid == group.asset_uid).map(|g| g.labels.len()).sum()
                            };
                            group_header(ui, rect, group_title(state, group), total,
                                group.collapsed && needle.is_empty());
                            if resp.clicked() {
                                action = Some((LabelingAction::ToggleGroup(group.id), widget_source(&resp, Via::List)));
                            }
                        }
                        ListRow::Labels(cells) => {
                            let paired = if reorder.enabled {
                                rows[..first + offset].iter().rev().find_map(|r| match r {
                                    ListRow::Group(g) => Some(state.groups[*g].asset_uid),
                                    _ => None,
                                }).flatten().filter(|p| state.paired(Some(*p)))
                            } else { None };
                            for (col, cell) in cells.into_iter().enumerate() {
                                let rect = label_cell(rect, col, if paired.is_some() { 2 } else { count });
                                let Some((gi, index)) = cell else {
                                    if let Some(parent) = paired {
                                        let resp = ui.interact(rect, ui.id().with(("append", parent, first + offset, col)), Sense::hover());
                                        if let Some(next) = column_target(ui, &resp, reorder.file_id, parent, col, None) {
                                            action = Some((next, ActionSource::user(By::Mouse, Some(Via::List))));
                                        }
                                    }
                                    continue;
                                };
                                let row = &state.groups[gi].labels[index];
                                let draggable = reorder.enabled && state.groups[gi].order_scope.is_some();
                                let resp = ui.interact(
                                    rect,
                                    ui.make_persistent_id(("label", row.key, row.track_uid)),
                                    if draggable { Sense::click_and_drag() } else if reorder.enabled { Sense::hover() } else { Sense::click() },
                                );
                                paint_row(
                                    ui,
                                    rect,
                                    &row.name,
                                    row.fill_pct,
                                    row.present,
                                    row.color,
                                    row.selected,
                                    row.primary,
                                    !reorder.enabled && row.key.is_some() && state.armed == row.key,
                                    resp.hovered(),
                                    (first + offset) % 2 == 1,
                                    draggable.then_some(row.moved),
                                );
                                if let Some(parent) = paired {
                                    if let Some(next) = column_target(ui, &resp, reorder.file_id, parent, col, Some(&row.name)) {
                                        action = Some((next, ActionSource::user(By::Mouse, Some(Via::List))));
                                    }
                                } else if draggable {
                                    let drag = RowDrag {
                                        file_id: reorder.file_id,
                                        group: state.groups[gi].id,
                                        file_index: row.file_index,
                                    };
                                    if let Some(next) = reorder_target(ui, &resp, drag, index) {
                                        action = Some((next, ActionSource::user(By::Mouse, Some(Via::List))));
                                    }
                                }
                                if reorder.enabled { continue; }
                                let gesture = ui.input(|i| modifier_gesture(i.modifiers));
                                if resp.clicked() {
                                    action = Some((if let Some(gesture) = gesture {
                                        LabelingAction::SelectTracks { list: MarkerList::Named, uid: row.track_uid, gesture }
                                    } else if resp.double_clicked() && row.primary && row.track_uid.is_some() {
                                        LabelingAction::FrameSelected
                                    } else {
                                        LabelingAction::SelectLabel { key: row.key, track_uid: row.track_uid, additive: false }
                                    }, widget_source(&resp, Via::List)));
                                }
                                if gesture.is_none() { resp.context_menu(|ui| {
                                    ui.add_enabled(false, egui::Button::new("Remove Marker"));
                                    ui.add_enabled(false, egui::Button::new("Label Marker"));
                                    let why = if row.track_uid.is_none() {
                                        Some("이 라벨에 연결된 마커가 없어요.")
                                    } else if row.selected {
                                        state.unlabel_reason()
                                    } else if row.key.is_none() {
                                        Some("이 마커의 라벨을 찾을 수 없어요.")
                                    } else {
                                        state.blocked_reason.as_deref()
                                    };
                                    let unlabel = ui.add_enabled(why.is_none(), egui::Button::new("Unlabel Marker(s)"));
                                    if let Some(why) = why {
                                        unlabel.on_disabled_hover_text(why);
                                    } else if unlabel.clicked() {
                                        action = Some((context_track_action(row, true), widget_source(&unlabel, Via::ContextMenu)));
                                        ui.close_menu();
                                    }
                                }); }
                            }
                            if count == 2 {
                                ui.painter().line_segment(
                                    [
                                        pos2(rect.center().x, rect.top()),
                                        pos2(rect.center().x, rect.bottom()),
                                    ],
                                    Stroke::new(1.0, theme::GRAPH_SEP),
                                );
                            }
                        }
                    }
                }
            });
            use crate::ui::key_focus::{region, Target};
            crate::model::action_source::Scroll::Named.record(ui.ctx(), list.state.offset.y);
            region(ui, list.inner_rect, if reorder.enabled { Target::Blocked } else { Target::NamedMarkers(state.view_slot) });
            draw_headers(
                ui,
                Rect::from_min_max(header.min, pos2(list.inner_rect.right(), header.bottom())),
                count,
                reorder.enabled,
                &mut action,
            );

            if reorder.enabled {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Changes apply to all files.").size(11.0).color(theme::TEXT_DIM));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let response = ui.add_sized([64.0, 24.0], egui::Button::new(RichText::new("Done").size(11.0)));
                        if response.clicked() {
                            action = Some((LabelingAction::SetReorder(false), widget_source(&response, Via::Button)));
                        }
                    });
                });
                ui.label(RichText::new("Unlabeled Markers").size(12.0).color(theme::TEXT_DIM));
                parent.advance_cursor_after_rect(ui.min_rect());
                return;
            }
            let (bar, drag) = ui.allocate_exact_size(vec2(width, GRIP), Sense::drag());
            let drag = drag.on_hover_cursor(egui::CursorIcon::ResizeVertical);
            let color = if drag.hovered() || drag.dragged() { theme::ACCENT } else { theme::TEXT_DIM };
            ui.painter().hline(bar.x_range(), bar.center().y, Stroke::new(1., theme::ROW_ALT));
            ui.painter().rect_filled(Rect::from_center_size(bar.center(), vec2(36., 3.)), 1., color);
            region(ui, bar, Target::Blocked);
            if drag.dragged() {
                let total = height + unlabeled_height;
                *split = list_heights(total, (height + drag.drag_delta().y) / total).0 / total;
            }
            if drag.drag_stopped() {
                crate::ui::action_queue::ui_action_from(ui.ctx(), widget_source(&drag, Via::Panel),
                    "label_divider", "Resized marker lists", || serde_json::json!({"split":*split}));
            }
            let (free_header, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
            let mut unlabeled_scroll = egui::ScrollArea::vertical()
                .id_salt("labeling_unlabeled")
                .max_height(unlabeled_height)
                .auto_shrink([false, false]);
            if let Some(index) = state.scroll_to_track.and_then(|uid| unlabeled.iter().position(|&i| state.unlabeled[i].uid == uid)) {
                let row = index % free_rows;
                let above = (unlabeled_height / pitch - 1.0).clamp(0.0, 3.0);
                unlabeled_scroll = unlabeled_scroll.vertical_scroll_offset(((row as f32 - above) * pitch).max(0.0));
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            let unlabeled_scroll = crate::model::action_source::Scroll::Unlabeled.restore(ui.ctx(), unlabeled_scroll);
            let unlabeled_list = unlabeled_scroll.show_rows(ui, ROW_H, free_rows, |ui, visible| {
                for line in visible {
                    let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
                    for col in 0..2 {
                        let Some(&index) = unlabeled.get(line + col * free_rows) else { continue };
                        let row = &state.unlabeled[index];
                        let rect = label_cell(band, col, 2);
                        let name = if rect.width() < 170.0 {
                            row.name.strip_prefix("Unlabeled ").unwrap_or(&row.name)
                        } else {
                            &row.name
                        };
                        let resp = ui.interact(
                            rect,
                            ui.make_persistent_id(("unlabeled", row.uid)),
                            Sense::click(),
                        );
                        paint_row(
                            ui,
                            rect,
                            name,
                            row.fill_pct,
                            row.present,
                            theme::UNLABELED,
                            row.selected,
                            row.primary,
                            false,
                            resp.hovered(),
                            line % 2 == 1,
                            None,
                        );
                        let gesture = ui.input(|i| modifier_gesture(i.modifiers));
                        if resp.clicked() || (resp.secondary_clicked() && !row.selected) {
                            action = Some((if let Some(gesture) = gesture {
                                LabelingAction::SelectTracks { list: MarkerList::Unlabeled, uid: Some(row.uid), gesture }
                            } else if resp.double_clicked() && row.primary {
                                LabelingAction::FrameSelected
                            } else {
                                LabelingAction::SelectUnlabeled { uid: row.uid, additive: false }
                            }, widget_source(&resp, Via::List)));
                        }
                        if gesture.is_none() { resp.context_menu(|ui| {
                            let multiple = row.selected && (state.selected_labeled_count != 0
                                || state.unlabeled.iter().any(|other| other.selected && other.uid != row.uid));
                            let add = additional_button(ui, multiple, state.sets_unread, state.blocked_reason.as_deref());
                            if add.clicked() {
                                let anchor = rect.left_center() - vec2(210.0, 38.0);
                                action = Some((LabelingAction::AddAdditional { uid: row.uid, anchor }, widget_source(&add, Via::ContextMenu)));
                                ui.close_menu();
                            }
                            let remove = ui.add_enabled(state.blocked_reason.is_none(), egui::Button::new("Remove Marker"));
                            if let Some(reason) = state.blocked_reason.as_deref() {
                                remove.on_disabled_hover_text(reason);
                            } else if remove.clicked() {
                                action = Some((LabelingAction::RemoveMarker, widget_source(&remove, Via::ContextMenu)));
                                ui.close_menu();
                            }
                        }); }
                    }
                    ui.painter().vline(band.center().x, band.y_range(), Stroke::new(1.0, theme::GRAPH_SEP));
                }
            });
            let header = Rect::from_min_max(free_header.min, pos2(unlabeled_list.inner_rect.right(), free_header.bottom()));
            ui.painter().vline(header.center().x, header.y_range(), Stroke::new(1.0, theme::GRAPH_SEP));
            for col in 0..2 {
                let cell = label_cell(header, col, 2);
                let x = cell.right() - 40.0;
                let y = cell.center().y;
                let pct = Rect::from_min_max(pos2(x, cell.top()), cell.max);
                let response = ui.interact(pct, ui.make_persistent_id(("free_sort", col)), Sense::click());
                if response.clicked() {
                    action = Some((LabelingAction::SortUnlabeled, widget_source(&response, Via::List)));
                }
                let font = FontId::proportional(12.0);
                let title = if cell.width() >= 150.0 { "Unlabeled Markers" } else { "Unlabeled" };
                ui.painter().with_clip_rect(Rect::from_min_max(cell.min, pos2(x, cell.bottom())))
                    .text(pos2(cell.left() + 4.0, y), Align2::LEFT_CENTER, title, font.clone(), theme::ACCENT);
                ui.painter().text(pos2(cell.right() - 8.0, y), Align2::RIGHT_CENTER, "%", font, theme::TEXT_DIM);
                if let Some(up) = state.unlabeled_sort {
                    let dy = if up { 3.0 } else { -3.0 };
                    ui.painter().add(egui::Shape::convex_polygon(vec![
                        pos2(x + 8.0, y - dy), pos2(x + 4.0, y + dy), pos2(x + 12.0, y + dy),
                    ], theme::ACCENT, Stroke::NONE));
                }
            }
            crate::model::action_source::Scroll::Unlabeled.record(ui.ctx(), unlabeled_list.state.offset.y);
            region(ui, unlabeled_list.inner_rect, Target::UnlabeledMarkers(state.view_slot));
            parent.advance_cursor_after_rect(ui.min_rect());
        });
    crate::model::action_source::Scroll::Labeling.record(ui.ctx(), pane.state.offset.y);
    action
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod labels_tests;
