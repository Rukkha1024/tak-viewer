//! Independent Labeling pane. Rows carry stable identities, not just display names.

use super::panels::{label_cell, label_columns, label_row_pairs, LinkedLabelPick, LABELS_TWO_COL_MIN};
use super::theme;
use crate::model::label_increment::IncrementMode;
pub use super::panels::{MarkerList, SelectionGesture};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, Ui};
use tak_core::edit::LabelKey;
use tak_core::tak::{uid_hex, Uid};

const ROW_H: f32 = 20.0;
pub(crate) const DEFAULT_SPLIT: f32 = 16. / 30.;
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
            fragment: false,
            spike_limit: 70,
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
    EditContextTrack { uid: Uid, unlabel: bool },
    Unlabel,
    RemoveMarker,
}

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

    #[cfg(test)]
    fn selection_summary(&self, reorder: bool) -> (String, String) {
        let selected: std::collections::HashSet<_> = self.groups.iter().flat_map(|g| &g.labels)
            .filter(|row| row.selected).filter_map(|row| row.track_uid)
            .chain(self.unlabeled.iter().filter(|row| row.selected).map(|row| row.uid)).collect();
        let mut visible = std::collections::HashSet::new();
        for row in list_rows(self, 1) {
            if let ListRow::Labels([Some((group, index)), _]) = row {
                if let Some(uid) = self.groups[group].labels[index].track_uid { visible.insert(uid); }
            }
        }
        if !reorder {
            let needle = self.filter.trim().to_lowercase();
            visible.extend(self.unlabeled.iter().filter(|row| self.matches_row(Some(row.uid), &row.name, &needle)).map(|row| row.uid));
        }
        let hidden = selected.difference(&visible).count();
        let target = self.groups.iter().flat_map(|g| &g.labels).find(|row| row.primary && row.selected)
            .map(|row| row.name.as_str())
            .or_else(|| self.unlabeled.iter().find(|row| row.primary && row.selected).map(|row| row.name.as_str()))
            .unwrap_or("—");
        (format!("{} selected ({} hidden)", selected.len(), hidden), format!("Pattern target: {target}"))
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

fn coverage_text(fill_pct: f32) -> String {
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
    let percent = p.layout_no_wrap(coverage_text(fill_pct), FontId::proportional(12.5), theme::TEXT);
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
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_owned(),
        FontId::proportional(13.0),
        color,
    );
    job.wrap.max_width = name_width;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let name = p.layout_job(job);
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

fn draw_headers(ui: &Ui, rect: Rect, count: usize, reorder: bool, action: &mut Option<LabelingAction>) {
    let p = ui.painter();
    for col in 0..count {
        let r = label_cell(rect, col, count);
        if !reorder {
            let resp = ui.interact(r, ui.make_persistent_id(("label_sort", col)), Sense::click());
            if resp.clicked() {
                let pct = resp.interact_pointer_pos().is_some_and(|pos| pos.x >= r.right() - 40.0);
                *action = Some(LabelingAction::SortColumn(pct.then_some(col)));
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

fn order_menu(ui: &mut Ui, rect: Rect, reorder: Reorder, action: &mut Option<LabelingAction>) {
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
                    *action = Some(next);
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

fn asset_picker(ui: &mut Ui, state: &LabelingState, width: f32, action: &mut Option<LabelingAction>) {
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
                if ui.selectable_label(state.asset_filter.is_none(), "All").clicked() {
                    *action = Some(LabelingAction::SetAssetFilter(None));
                }
                for asset in &state.assets {
                    if ui.selectable_label(state.asset_filter == Some(asset.uid), asset_name(asset, &state.assets)).clicked() {
                        *action = Some(LabelingAction::SetAssetFilter(Some(asset.uid)));
                    }
                }
            })
    }).inner.response;
    response.on_hover_text(selected).on_disabled_hover_text("3D 선택에 맞춰 표시하고 있어요.");
}

fn search(ui: &mut Ui, state: &LabelingState, width: f32, action: &mut Option<LabelingAction>) {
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
        crate::app::history::action_log::ui_action(ui.ctx(), "search", "Committed marker search", ||
            serde_json::json!({"query": filter}));
    }
    if response.changed() {
        *action = Some(LabelingAction::SetFilter(filter));
    }
}

fn range_options(ui: &mut Ui, state: &LabelingState, action: &mut Option<LabelingAction>) {
    ui.horizontal_wrapped(|ui| {
        if ui.radio(!state.fragment, "Selected/All").clicked() {
            *action = Some(LabelingAction::SetFragment(false));
        }
        if ui.radio(state.fragment, "Fragment/Spike").clicked() {
            *action = Some(LabelingAction::SetFragment(true));
        }
    });
    ui.add_enabled_ui(state.fragment, |ui| {
        ui.horizontal_wrapped(|ui| {
            let mut spike = state.spike_limit;
            let mut gap = state.gap_limit;
            ui.label("Max Spike");
            if ui.add(egui::DragValue::new(&mut spike).suffix(" mm/frame"))
                .on_hover_text("화면에 표시하는 거리 기준이에요. 파일의 단위는 확인되지 않았어요.").changed() {
                *action = Some(LabelingAction::SetSpikeLimit(spike));
            }
            ui.label("Max Gap");
            if ui.add(egui::DragValue::new(&mut gap).suffix(" frames")).changed() {
                *action = Some(LabelingAction::SetGapLimit(gap));
            }
        });
    });
}

fn controls(ui: &mut Ui, state: &LabelingState, reorder: Reorder, action: &mut Option<LabelingAction>) {
    let scale = (ui.available_width() / 365.).clamp(0.6, 1.);
    let mode_size = 10. * scale;
    let min_size = |width| vec2(width * scale, 24.);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5. * scale;
        ui.spacing_mut().interact_size.y = 24.;
        ui.spacing_mut().button_padding.x = 2. * scale;
        let active = !reorder.enabled && state.mode == LabelingMode::QuickLabel;
        let button = egui::Button::new(RichText::new("QuickLabel  Q").size(11. * scale))
            .selected(active).min_size(min_size(84.));
        if ui.add_enabled(!reorder.enabled, button)
            .on_disabled_hover_text(QUICK_REORDER).clicked() {
            *action = Some(LabelingAction::SetMode(state.mode.toggled()));
        }
        let why = if reorder.enabled {
            Some("순서 변경을 끝낸 뒤 라벨을 지울 수 있어요.")
        } else {
            state.unlabel_reason()
        };
        let unlabel = ui.add_enabled(why.is_none(), egui::Button::new(RichText::new("Unlabel  Shift+D").size(mode_size)).min_size(min_size(84.)));
        if let Some(why) = why {
            unlabel.on_disabled_hover_text(why);
        } else if unlabel.clicked() {
            *action = Some(LabelingAction::Unlabel);
        }
        ui.add_enabled_ui(!reorder.enabled, |ui| {
            for (arrow, on, tip, change) in [
                ("←", state.backward, "Apply label backwards", LabelingAction::SetBackward(!state.backward)),
                ("→", state.forward, "Apply label forwards", LabelingAction::SetForward(!state.forward)),
            ] {
                if ui.add(egui::Button::new(arrow).selected(on).min_size(min_size(26.))).on_hover_text(tip).clicked() {
                    *action = Some(change);
                }
            }
            ui.menu_button(RichText::new("Increment").size(mode_size), |ui| {
                for (mode, title) in [
                    (IncrementMode::Stay, "Do not increment after labeling"),
                    (IncrementMode::Next, "Go to next label"),
                    (IncrementMode::NextMissing, "Go to next unlabeled marker"),
                ] {
                    if ui.radio(state.increment == mode, title).clicked() {
                        *action = Some(LabelingAction::SetIncrement(mode));
                        ui.close_menu();
                    }
                }
            });
        });
        let toggle = if reorder.enabled {
            egui::Button::new(RichText::new("Reorder: On").size(mode_size)).fill(theme::PICKED_ROW)
        } else {
            egui::Button::new(RichText::new("Reorder: Off").size(mode_size))
        };
        if ui.add(toggle.min_size(min_size(63.))).clicked() {
            *action = Some(LabelingAction::SetReorder(!reorder.enabled));
        }
    });
    if !reorder.enabled {
        let range = if state.fragment { "Fragment/Spike" } else { "Selected/All" };
        let mut line = egui::text::LayoutJob::default();
        let mut append = |s: &str, color| line.append(s, 0., egui::TextFormat {
            font_id: FontId::proportional(10. * scale), color, ..Default::default()
        });
        append("Labeling Range  ", theme::TEXT);
        append(range, theme::ACCENT);
        append(&format!("   Max Spike {} mm/frame   Max Gap {} frames", state.spike_limit, state.gap_limit),
            if state.fragment { theme::TEXT } else { theme::TEXT_DIM });
        let width = ui.available_width();
        let measured = ui.fonts(|fonts| fonts.layout_job(line.clone()).size().x);
        let fit = ((width - 32.) / measured).min(1.);
        for section in &mut line.sections {
            section.format.font_id.size *= fit;
        }
        let response = ui.add(egui::Button::new(line).min_size(vec2(width, 22.)).truncate());
        let c = response.rect.right_center() - vec2(8., 0.);
        ui.painter().add(egui::Shape::convex_polygon(vec![
            c + vec2(-3., -2.), c + vec2(3., -2.), c + vec2(0., 2.),
        ], theme::TEXT, Stroke::NONE));
        let popup = response.id.with("range");
        if response.clicked() {
            ui.memory_mut(|m| m.toggle_popup(popup));
        }
        egui::popup_below_widget(ui, popup, &response, egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| range_options(ui, state, action));
    }
}

fn labeling_header(ui: &mut Ui, state: &LabelingState, reorder: Reorder, action: &mut Option<LabelingAction>) {
    ui.horizontal(|ui| {
        let total: usize = state.groups.iter().map(|group| group.labels.len()).sum();
        let present = state.groups.iter().flat_map(|group| &group.labels)
            .filter(|row| row.track_uid.is_some() && row.present).count();
        let heading = ui.label(RichText::new("Labeled").family(theme::title_family(ui.ctx())).size(14.0));
        crate::app::input::key_focus::region(ui, heading.rect, crate::app::input::key_focus::Target::Blocked);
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
            if ui.checkbox(&mut link, "Link to 3D Selection").changed() {
                *action = Some(LabelingAction::SetLinkTo3d(link));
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
    show_with_split(ui, state, reorder, &mut split)
}

pub(crate) fn show_with_split(ui: &mut Ui, state: &LabelingState, reorder: Reorder, split: &mut f32) -> Option<LabelingAction> {
    let pane_width = ui.available_width();
    egui::Frame::none().inner_margin(egui::Margin { bottom: 6., ..Default::default() })
        .show(ui, |ui| show_content(ui, state, reorder, pane_width, split)).inner
}

fn show_content(ui: &mut Ui, state: &LabelingState, reorder: Reorder, pane_width: f32, split: &mut f32) -> Option<LabelingAction> {
    let mut action = None;
    let panel_height = ui.available_height();
    egui::ScrollArea::vertical()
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
                                action = Some(LabelingAction::ToggleGroup(group.id));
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
                                            action = Some(next);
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
                                        action = Some(next);
                                    }
                                } else if draggable {
                                    let drag = RowDrag {
                                        file_id: reorder.file_id,
                                        group: state.groups[gi].id,
                                        file_index: row.file_index,
                                    };
                                    if let Some(next) = reorder_target(ui, &resp, drag, index) {
                                        action = Some(next);
                                    }
                                }
                                if reorder.enabled { continue; }
                                let gesture = ui.input(|i| modifier_gesture(i.modifiers));
                                if resp.clicked() {
                                    action = Some(if let Some(gesture) = gesture {
                                        LabelingAction::SelectTracks { list: MarkerList::Named, uid: row.track_uid, gesture }
                                    } else if resp.double_clicked() && row.primary && row.track_uid.is_some() {
                                        LabelingAction::FrameSelected
                                    } else {
                                        LabelingAction::SelectLabel { key: row.key, track_uid: row.track_uid, additive: false }
                                    });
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
                                        action = Some(context_track_action(row, true));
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
            use crate::app::input::key_focus::{region, Target};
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
                        if ui.add_sized([64.0, 24.0], egui::Button::new(RichText::new("Done").size(11.0))).clicked() {
                            action = Some(LabelingAction::SetReorder(false));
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
                            action = Some(if let Some(gesture) = gesture {
                                LabelingAction::SelectTracks { list: MarkerList::Unlabeled, uid: Some(row.uid), gesture }
                            } else if resp.double_clicked() && row.primary {
                                LabelingAction::FrameSelected
                            } else {
                                LabelingAction::SelectUnlabeled { uid: row.uid, additive: false }
                            });
                        }
                        if gesture.is_none() { resp.context_menu(|ui| {
                            let remove = ui.add_enabled(state.blocked_reason.is_none(), egui::Button::new("Remove Marker"));
                            if let Some(reason) = state.blocked_reason.as_deref() {
                                remove.on_disabled_hover_text(reason);
                            } else if remove.clicked() {
                                action = Some(LabelingAction::RemoveMarker);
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
                if ui.interact(pct, ui.make_persistent_id(("free_sort", col)), Sense::click()).clicked() {
                    action = Some(LabelingAction::SortUnlabeled);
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
            region(ui, unlabeled_list.inner_rect, Target::UnlabeledMarkers(state.view_slot));
            parent.advance_cursor_after_rect(ui.min_rect());
        });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput};

    fn label(index: u8, present: bool) -> LabelRow {
        LabelRow {
            key: Some(LabelKey {
                parent: [7; 16],
                slot: index as i32 + 1,
            }),
            track_uid: Some([index; 16]),
            has_samples: true,
            name: format!("L{index:02}"),
            file_index: usize::from(index),
            moved: false,
            color: theme::ACCENT,
            fill_pct: 90.0,
            present,
            selected: false,
            primary: false,
        }
    }

    fn state(count: u8) -> LabelingState {
        let mut labels: Vec<_> = (0..count).map(|i| label(i, i != 2)).collect();
        if count > 2 {
            labels[2].selected = true;
            labels[2].primary = true;
        }
        LabelingState {
            assets: vec![AssetChoice {
                uid: [7; 16],
                name: "Asset".into(),
            }],
            groups: vec![LabelGroup {
                id: 1,
                asset_uid: Some([7; 16]),
                order_scope: Some("set:Asset".into()),
                title: "Asset · Markers".into(),
                collapsed: false,
                labels,
            }],
            unlabeled: vec![UnlabeledRow {
                uid: [99; 16],
                name: "Unlabeled 99".into(),
                fill_pct: 99.8,
                present: false,
                selected: false,
                primary: false,
            }],
            armed: (count > 2).then_some(LabelKey {
                parent: [7; 16],
                slot: 3,
            }),
            selected_labeled_count: usize::from(count > 2),
            ..Default::default()
        }
    }

    fn draw(
        ctx: &egui::Context,
        state: &LabelingState,
        width: f32,
        events: Vec<Event>,
    ) -> (egui::FullOutput, Option<LabelingAction>) {
        draw_with_reorder(ctx, state, width, events, Reorder::default())
    }

    fn draw_with_reorder(
        ctx: &egui::Context,
        state: &LabelingState,
        width: f32,
        events: Vec<Event>,
        reorder: Reorder,
    ) -> (egui::FullOutput, Option<LabelingAction>) {
        let modifiers = events
            .iter()
            .filter_map(|event| match event {
                Event::PointerButton { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .last()
            .unwrap_or_default();
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 900.0))),
            focused: true,
            modifiers,
            events,
            ..Default::default()
        };
        let mut action = None;
        let output = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                action = show(ui, state, reorder);
            });
        });
        (output, action)
    }

    struct Painted {
        text: String,
        rect: Rect,
        color: Color32,
        clip: Rect,
        elided: bool,
    }

    fn texts(output: &egui::FullOutput) -> Vec<Painted> {
        fn walk(shape: &egui::Shape, clip: Rect, out: &mut Vec<Painted>) {
            match shape {
                egui::Shape::Text(t) => out.push(Painted {
                    text: t.galley.text().to_owned(),
                    rect: Rect::from_min_size(t.pos, t.galley.size()),
                    clip,
                    color: t
                        .galley
                        .job
                        .sections
                        .first()
                        .map_or(t.fallback_color, |s| s.format.color),
                    elided: t.galley.elided,
                }),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for shape in &output.shapes {
            walk(&shape.shape, shape.clip_rect, &mut found);
        }
        found
    }

    fn click(
        ctx: &egui::Context,
        state: &LabelingState,
        name: &str,
        modifiers: Modifiers,
        button: PointerButton,
    ) -> Option<LabelingAction> {
        let (output, _) = draw(ctx, state, 440.0, vec![]);
        let found = texts(&output);
        let at = found
            .iter()
            .find(|item| item.text == name)
            .unwrap_or_else(|| panic!("missing {name}"))
            .rect
            .center();
        click_at(ctx, state, at, modifiers, button)
    }

    fn click_at(ctx: &egui::Context, state: &LabelingState, at: egui::Pos2,
        modifiers: Modifiers, button: PointerButton) -> Option<LabelingAction> {
        let event = |pressed| Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers,
        };
        draw(ctx, state, 440.0, vec![Event::PointerMoved(at)]);
        draw(ctx, state, 440.0, vec![event(true)]);
        draw(ctx, state, 440.0, vec![event(false)]).1
    }

    fn free_rows(n: u8) -> LabelingState {
        let mut st = state(2);
        st.unlabeled = (0..n).map(|i| UnlabeledRow {
            uid: [i; 16], name: format!("Free {i}"), fill_pct: (i ^ 1) as f32,
            ..st.unlabeled[0].clone()
        }).collect();
        st
    }

    #[test]
    fn free_list_columns_read_down_left_first() {
        let painted = texts(&draw(&egui::Context::default(), &free_rows(5), 440., vec![]).0);
        let pos = |name| painted.iter().find(|t| t.text == name).unwrap().rect.center();
        assert_eq!(pos("Free 0").y, pos("Free 3").y);
        assert!(pos("Free 3").x > pos("Free 0").x + 150.);
        assert!(pos("Free 2").y > pos("Free 4").y);
    }

    #[test]
    fn free_list_narrow_cells_keep_numbers() {
        let mut st = free_rows(2);
        st.unlabeled[0].name = "Unlabeled 5060".into();
        st.unlabeled[1].name = "Unlabeled 5090".into();
        let painted = texts(&draw(&egui::Context::default(), &st, 276., vec![]).0);
        for id in ["5060", "5090"] {
            assert!(painted.iter().any(|t| t.text == id && !t.elided));
        }
    }

    #[test]
    fn controls_and_list_boundary_ignore_population() {
        for width in [376., 388., 404.] {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let mut boundary = None;
            for n in [0, 2, 100] {
                let items = texts(&draw(&ctx, &free_rows(n), width + 16., vec![]).0);
                let at = |name| items.iter().find(|t| t.text == name).unwrap().rect;
                let y = at("QuickLabel  Q").center().y;
                for name in ["Unlabel  Shift+D", "←", "→", "Increment", "Reorder: Off"] {
                    assert!((at(name).center().y - y).abs() < 2. && at(name).right() <= width + 8.);
                }
                assert!(!items.iter().any(|t| t.text.contains("Select Mode") || t.text.contains("Red = missing")));
                assert!(items.iter().any(|t| t.text.starts_with("Labeling Range") && !t.elided));
                let top = at("Unlabeled Markers").top();
                assert_eq!(*boundary.get_or_insert(top), top);
            }
        }
        assert_eq!(list_heights(600., DEFAULT_SPLIT), (320., 280.));
        assert_eq!(list_heights(600., -1.), (80., 520.));
        assert_eq!(list_heights(600., 2.), (520., 80.));
    }

    #[test]
    fn splitter_drag_resizes_both_viewports_and_stops_at_four_rows() {
        let ctx = egui::Context::default();
        let st = free_rows(100);
        let frame = |split: &mut f32, events| ctx.run(RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(440., 900.))),
            focused: true, events, ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                show_with_split(ui, &st, Reorder::default(), split);
            });
        });
        let mut split = DEFAULT_SPLIT;
        let out = frame(&mut split, vec![]);
        let at = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.rect.size() == vec2(36., 3.) => Some(r.rect.center()),
            _ => None,
        }).unwrap();
        let hover = frame(&mut split, vec![Event::PointerMoved(at)]);
        assert_eq!(hover.platform_output.cursor_icon, egui::CursorIcon::ResizeVertical);
        frame(&mut split, vec![Event::PointerButton {
            pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE,
        }]);
        frame(&mut split, vec![Event::PointerMoved(at + vec2(0., 800.))]);
        assert!(split > 0.8 && split < 0.9, "{split}");
        frame(&mut split, vec![Event::PointerMoved(at - vec2(0., 800.))]);
        assert!(split > 0.1 && split < 0.2, "{split}");
    }

    #[test]
    fn free_list_grows_past_six_rows() {
        let painted = texts(&draw(&egui::Context::default(), &free_rows(100), 440., vec![]).0);
        assert!(painted.iter().any(|t| t.text == "Free 12" && t.clip.contains_rect(t.rect)));
    }

    #[test]
    fn free_list_percent_cycles_both_columns() {
        let mut st = free_rows(4);
        let ctx = egui::Context::default();
        for (col, order) in [(1, [1,0,3,2]), (0, [2,3,0,1]), (1, [0,1,2,3])] {
            let painted = texts(&draw(&ctx, &st, 440., vec![]).0);
            let at = painted.iter().filter(|t| t.text == "%").nth(2 + col).unwrap().rect.center();
            let action = click_at(&ctx, &st, at, Modifiers::NONE, PointerButton::Primary);
            assert_eq!(action, Some(LabelingAction::SortUnlabeled));
            st.cycle_unlabeled_sort();
            assert_eq!(st.track_order(MarkerList::Unlabeled), order.map(|i| [i; 16]));
        }
    }

    // live2 §1, shots 12–18.
    #[test]
    fn live2_right_initial_and_clickable_coverage() {
        let mut st = state(5);
        st.groups[0].labels[1].name = "RBAK".into();
        st.groups[0].labels[3].name = "RFHD".into();
        for (row, pct) in st.groups[0].labels.iter_mut().zip([50., 90., 10., 20., 80.]) {
            row.fill_pct = pct;
        }
        let ctx = egui::Context::default();
        for (header, left) in [("%", [2,0,4]), ("%", [4,0,2]), ("%", [2,0,4]), ("Label", [0,2,4])] {
            let action = click(&ctx, &st, header, Modifiers::NONE, PointerButton::Primary);
            let Some(LabelingAction::SortColumn(column)) = action else { panic!("{action:?}") };
            assert_eq!(column, (header == "%").then_some(0));
            st.sort_column(column);
            let order = [left[0], left[1], left[2], 1, 3];
            assert_eq!(ordered_labels(&st, 2), order.map(|i: usize| st.groups[0].labels[i].key.unwrap()));
            assert_eq!(list_rows(&st, 2), [
                ListRow::Group(0),
                ListRow::Labels([Some((0,left[0])), Some((0,1))]),
                ListRow::Labels([Some((0,left[1])), Some((0,3))]),
                ListRow::Labels([Some((0,left[2])), None]),
            ]);
        }
        st.groups[0].labels[0].name = "RASI".into();
        assert_eq!(list_rows(&st, 2).last(), Some(&ListRow::Labels([None, Some((0,3))])));
    }

    fn save_snapshot(ctx: &egui::Context, output: egui::FullOutput) {
        let Some(dir) = std::env::var_os("TAK_W2_2D_SNAPSHOT_DIR") else {
            return;
        };
        let mut textures = crate::pictures::soft_render::Textures::default();
        textures.set(&output.textures_delta);
        let prims = ctx.tessellate(output.shapes, output.pixels_per_point);
        let image = crate::pictures::soft_render::paint(
            &prims,
            &textures,
            [440, 900],
            output.pixels_per_point,
            Color32::BLACK,
        );
        let rgba: Vec<_> = image
            .pixels
            .iter()
            .flat_map(|pixel| pixel.to_array())
            .collect();
        crate::pictures::shot::save_png(
            &std::path::PathBuf::from(dir).join("labeling.png"),
            440,
            900,
            &rgba,
        )
        .unwrap();
    }

    /// Shift range and the S / A keys read this order, so it must be what is painted.
    #[test]
    fn displayed_order_is_the_painted_order_with_sort_saved_order_search_and_folds() {
        const NAMES: [&str; 8] = ["LFHD", "RFHD", "LBHD", "RBHD", "LSHO", "RSHO", "LKNE", "RKNE"];
        for case in 0..32 {
            let [narrow, saved, sorted, search, conventional] = [1, 2, 4, 8, 16].map(|bit| case & bit != 0);
            let ctx = egui::Context::default();
            let mut st = state(NAMES.len() as u8);
            for (i, (row, name)) in st.groups[0].labels.iter_mut().zip(NAMES).enumerate() {
                row.name = name.into();
                row.fill_pct = [40., 10., 30., 80., 20., 60., 70., 50.][i];
                row.has_samples = true;
            }
            st.definition_order = false;
            if conventional { st.groups[0].order_scope = Some(crate::model::marker_order::CONVENTIONAL.into()); }
            if saved { st.saved_columns = Some([["LKNE", "RFHD", "LFHD", "LBHD"], ["RKNE", "LSHO", "RBHD", "RSHO"]].map(|c| c.map(String::from).to_vec())); }
            if sorted { st.coverage_sort = [Some(false), Some(true)]; }
            if search { st.filter = "h".into(); }
            let painted = texts(&draw(&ctx, &st, if narrow { 230. } else { 440. }, vec![]).0);
            // The search box holds "h" only, so every full name is a row.
            let mut rows: Vec<_> = painted.iter().filter(|t| NAMES.contains(&t.text.as_str()))
                .map(|t| ((t.rect.left() / 100.) as i32, t.rect.top() as i32, t.text.clone())).collect();
            rows.sort();
            let rows: Vec<_> = rows.into_iter().map(|r| r.2).collect();
            let names = |st: &LabelingState, hidden| st.displayed_order(hidden).into_iter().map(|row| row.name.clone()).collect::<Vec<_>>();
            assert_eq!(names(&st, false), rows, "case {case}");
            let all = names(&st, true);
            assert_eq!(all.len(), NAMES.len());
            assert_eq!(all.iter().filter(|n| rows.contains(n)).cloned().collect::<Vec<_>>(), rows, "case {case}: hidden rows only come between");
            st.filter.clear();
            st.groups[0].collapsed = true;
            assert_eq!((names(&st, false).len(), names(&st, true)), (0, all), "case {case}: a fold hides, it does not move");
        }
    }

    #[test]
    fn conventional_pointer_crosses_columns_and_appends() {
        let ctx = egui::Context::default();
        let mut st = state(4);
        st.groups[0].order_scope = Some(crate::model::marker_order::CONVENTIONAL.into());
        for (row, name) in st.groups[0].labels.iter_mut().zip(["LFHD","LBHD","RBHD","RFHD"]) {
            row.name = name.into();
        }
        let reorder = Reorder { enabled: true, file_id: 3, ..Default::default() };
        let draw = |events| draw_with_reorder(&ctx, &st, 340., events, reorder);
        let painted = texts(&draw(vec![]).0);
        let point = |name| painted.iter().find(|item| item.text == name).unwrap().rect.center();
        assert!(point("RBHD").x > point("LFHD").x);
        assert_eq!(st.move_column([7;16], "LFHD", 0, Some("LBHD")).unwrap()[0], ["LBHD","LFHD"]);
        let button = |pos, pressed| Event::PointerButton {
            pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
        };
        for (name, target, side, before) in [
            ("LFHD", point("RFHD"), 1, Some("RFHD")),
            ("RBHD", point("LFHD"), 0, Some("LFHD")),
            ("LBHD", point("RFHD") + vec2(0., ROW_H), 1, None),
        ] {
            let source = point(name);
            draw(vec![Event::PointerMoved(source)]);
            draw(vec![button(source, true)]);
            draw(vec![Event::PointerMoved(target)]);
            assert_eq!(draw(vec![button(target, false)]).1, Some(LabelingAction::MoveColumn {
                parent: [7;16], name: name.into(), side, before: before.map(str::to_owned),
            }));
        }
    }

    #[test]
    fn reorder_drags_between_columns_and_ignores_row_clicks_and_other_groups() {
        let ctx = egui::Context::default();
        let mut st = state(5);
        st.groups[0].labels.swap(0, 1);
        crate::model::marker_order::mark_moved(&mut st.groups[0].labels);
        st.groups.push(LabelGroup {
            id: 2,
            asset_uid: None,
            order_scope: Some("extra".into()),
            title: "Extra Markers".into(),
            collapsed: false,
            labels: vec![LabelRow { file_index: 0, ..label(9, true) }],
        });
        let reorder = Reorder { enabled: true, file_id: 3, ..Default::default() };
        let draw = |events| draw_with_reorder(&ctx, &st, 440.0, events, reorder);
        let (output, _) = draw(vec![]);
        let painted = texts(&output);
        assert_eq!(painted.iter().filter(|item| item.text == "Moved").count(), 1);
        assert!(painted.iter().all(|item| item.text != "Unlabeled 99"));
        let point = |name| painted.iter().find(|item| item.text == name).unwrap().rect.center();
        let source = point("L03");
        let first = point("L01") - vec2(0.0, 4.0);
        assert!(source.x > first.x, "drag starts in the right column");
        let button = |pos, pressed| Event::PointerButton {
            pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
        };
        draw(vec![Event::PointerMoved(source)]);
        assert_eq!(draw(vec![button(source, true)]).1, None);
        assert_eq!(draw(vec![button(source, false)]).1, None);
        for (target, expected) in [
            (point("L09"), None),
            (first, Some(LabelingAction::MoveLabel { group: 1, source: 3, boundary: 0 })),
        ] {
            draw(vec![Event::PointerMoved(source)]);
            assert_eq!(draw(vec![button(source, true)]).1, None);
            draw(vec![Event::PointerMoved(target)]);
            assert_eq!(draw(vec![button(target, false)]).1, expected);
        }
        let done = point("Done");
        draw(vec![Event::PointerMoved(done)]);
        draw(vec![button(done, true)]);
        assert_eq!(draw(vec![button(done, false)]).1, Some(LabelingAction::SetReorder(false)));
    }

    #[test]
    fn order_menu_aligns_to_icon_and_dispatches_both_actions() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.0);
        let st = state(5);
        let reorder = Reorder {
            enabled: true,
            can_reset: true,
            can_add: true,
            ..Default::default()
        };
        let draw = |reorder, events| draw_with_reorder(&ctx, &st, 515.0, events, reorder);
        let click_at = |reorder, pos| {
            let button = |pressed| Event::PointerButton {
                pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
            };
            draw(reorder, vec![Event::PointerMoved(pos)]);
            draw(reorder, vec![button(true)]);
            draw(reorder, vec![button(false)]).1
        };

        let (out, _) = draw(reorder, vec![]);
        let options = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Path(path) if path.points.len() == 3 && path.stroke.width == 1.3
                && path.points[0].x < path.points[1].x && path.points[1].x < path.points[2].x =>
            {
                Some(path.points[1] - vec2(4.0, 5.0))
            }
            _ => None,
        }).expect("painted down arrow");
        let search = texts(&out).into_iter().find(|t| t.text == "Search").unwrap();
        assert!(options.x > 470.0 && options.x > search.rect.right());
        assert!((options.y - search.rect.center().y).abs() < 2.0);
        for (item, expected) in [
            ("Use file order", LabelingAction::UseFileOrder),
            ("Add names from open files", LabelingAction::AddOpenNames),
        ] {
            assert!(!texts(&draw(reorder, vec![]).0).iter().any(|t| t.text == item));
            assert_eq!(click_at(reorder, options), None);
            let (out, _) = draw(reorder, vec![]);
            let picked = out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r)
                if r.fill == theme::PICKED_ROW && r.rect.center().distance(options) < 1.0));
            assert!(picked, "open Order options icon is highlighted");
            let popup = out.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Vec(shapes) => Some(shapes),
                _ => None,
            }).find_map(|shapes| match shapes.as_slice() {
                [_, egui::Shape::Rect(frame)] if frame.rect.top() > options.y
                    && (frame.rect.width() - 200.0).abs() < 3.0 => Some(frame.rect),
                _ => None,
            }).expect("floating menu frame with shadow");
            assert!((popup.right() - (options.x + 12.0)).abs() < 2.0, "{popup:?} vs {options:?}");
            let pos = texts(&out).iter().find(|t| t.text == item)
                .unwrap_or_else(|| panic!("missing {item} in Order options")).rect.center();
            assert_eq!(click_at(reorder, pos), Some(expected));
        }
    }

    #[test]
    fn conventional_pairs_with_and_without_extras() {
        let mut st = state(39);
        st.groups[0].order_scope = Some("set:Conventional Full Body (39)".into());
        let left = "LFHD LBHD C7 T10 RBAK LSHO LUPA LELB LFRM LWRB LWRA LFIN LPSI LASI LTHI LKNE LTIB LANK LHEE LTOE";
        let right = "RBHD RFHD CLAV STRN RSHO RUPA RELB RFRM RWRB RWRA RFIN RPSI RASI RTHI RKNE RTIB RANK RHEE RTOE";
        for (row, name) in st.groups[0].labels.iter_mut().rev().zip(left.split_whitespace().chain(right.split_whitespace())) {
            row.name = name.into();
        }
        let columns = |s: &LabelingState, n| {
            let mut sides = [Vec::new(), Vec::new()];
            for row in list_rows(s, n) {
                if let ListRow::Labels(cells) = row {
                    for (side, cell) in sides.iter_mut().zip(cells) {
                        if let Some((g, i)) = cell { side.push(s.groups[g].labels[i].name.clone()); }
                    }
                }
            }
            sides.map(|v| v.join(" "))
        };
        assert_eq!(columns(&st, 2), [left, right]);
        assert!(columns(&st, 1)[0].starts_with("LFHD RBHD LBHD RFHD C7 CLAV T10 STRN RBAK RSHO "));
        let mut extra = state(8).groups.remove(0);
        extra.order_scope = Some("extra".into());
        for (row, name) in extra.labels.iter_mut().zip("LUArm_3 RUArm_3 LShin_3 LFoot_3 RShin_3 RFoot_3 LFoot_4 RFoot_4".split_whitespace()) {
            row.name = name.into();
        }
        st.groups.insert(0, extra);
        assert_eq!(columns(&st, 2), [format!("{left} LUArm_3 LShin_3 LFoot_3 LFoot_4"), format!("{right} RUArm_3 RShin_3 RFoot_3 RFoot_4")]);
        st.groups[1].labels.retain(|r| r.name != "RBHD");
        assert!(columns(&st, 2)[1].starts_with("RFHD CLAV STRN "));
        st.groups[1].order_scope = Some("set:Other".into());
        assert!(columns(&st, 2)[1].contains("RBAK"));
    }

    #[test]
    fn column_major_order_filter_and_fold_use_existing_layout_rules() {
        let mut st = state(5);
        st.groups[0].labels[3].name = "R3".into();
        st.groups[0].labels[4].name = "R4".into();
        assert_eq!((label_columns(259.9), label_columns(260.0)), (1, 2));
        let layout: Vec<_> = list_rows(&st, 2)
            .iter()
            .filter_map(|row| match *row {
                ListRow::Labels([Some((_, left)), right]) => Some((left, right.map(|(_, i)| i))),
                _ => None,
            })
            .collect();
        assert_eq!(layout, [(0, Some(3)), (1, Some(4)), (2, None)]);
        assert_eq!(list_rows(&st, 1).len(), 6);
        st.groups[0].collapsed = true;
        assert_eq!(list_rows(&st, 2).len(), 1);
        st.asset_filter = Some([8; 16]);
        assert!(list_rows(&st, 2).is_empty());
    }

    #[test]
    fn search_reveals_folded_matches_and_step_increment_order_matches_the_visible_list() {
        let mut st = state(5);
        for (row, name) in st.groups[0].labels.iter_mut().zip(["keep A", "skip", "Keep B", "keep C", "other"]) {
            row.name = name.into();
        }
        st.groups[0].collapsed = true;
        assert!(visible_labels(&st).is_empty());
        st.filter = "  KEEP  ".into();
        assert_eq!(list_rows(&st, 2), list_rows(&st, 1));
        assert_eq!(visible_labels(&st), [0, 2, 3].map(|i| st.groups[0].labels[i].key.unwrap()));
        st.asset_filter = Some([8; 16]);
        assert!(visible_labels(&st).is_empty());
        st.asset_filter = None;
        st.filter = "missing".into();
        assert!(list_rows(&st, 2).is_empty());
    }

    #[test]
    fn search_filters_both_lists_but_totals_include_declarations_and_ignore_filters() {
        let ctx = egui::Context::default();
        let mut st = state(5);
        st.groups[0].labels[4].track_uid = None;
        st.groups[0].labels[4].present = false;
        st.filter = "unlabeled".into();
        let out = draw(&ctx, &st, 440.0, vec![]).0;
        let painted = texts(&out);
        assert!(painted.iter().any(|t| t.text == "3 / 5 at frame 0"));
        assert!(painted.iter().any(|t| t.text == "Unlabeled 99"));
        assert!(!painted.iter().any(|t| t.text == "L00"));
        st.filter = "L00".into();
        let out = draw(&ctx, &st, 440.0, vec![]).0;
        let painted = texts(&out);
        assert!(painted.iter().any(|t| t.text == "3 / 5 at frame 0"));
        assert!(!painted.iter().any(|t| t.text == "Unlabeled 99"));
    }

    #[test]
    fn search_field_accepts_typing_and_keeps_text_field_undo() {
        let ctx = egui::Context::default();
        let mut st = state(5);
        let draw = |ctx: &egui::Context, st: &LabelingState, width, events| {
            draw_with_reorder(ctx, st, width, events, Reorder { enabled: true, ..Default::default() })
        };
        let out = draw(&ctx, &st, 440.0, vec![]).0;
        let pos = texts(&out).into_iter().find(|t| t.text == "Search").unwrap().rect.center();
        for pressed in [true, false] {
            draw(&ctx, &st, 440.0, vec![Event::PointerMoved(pos), Event::PointerButton {
                pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
            }]);
        }
        assert!(ctx.wants_keyboard_input());
        assert_eq!(draw(&ctx, &st, 440.0, vec![Event::Text("L00".into())]).1,
            Some(LabelingAction::SetFilter("L00".into())));
        st.filter = "L00".into();
        let _ = draw(&ctx, &st, 440.0, vec![]);
        let painted = texts(&draw(&ctx, &st, 440.0, vec![]).0);
        assert!(painted.iter().any(|t| t.text == "L00"));
        assert!(!painted.iter().any(|t| t.text == "L01"));
        let undo = Event::Key {
            key: egui::Key::Z, physical_key: None, pressed: true, repeat: false,
            modifiers: Modifiers { ctrl: true, command: true, ..Default::default() },
        };
        assert_eq!(draw(&ctx, &st, 440.0, vec![undo]).1,
            Some(LabelingAction::SetFilter(String::new())));
    }

    #[test]
    fn uid_scroll_reaches_extra_markers_without_label_keys_and_unlabeled_trajectories() {
        for unlabeled in [false, true] {
            let ctx = egui::Context::default();
            let mut st = state(200);
            for row in &mut st.groups[0].labels { row.key = None; }
            if unlabeled {
                st.unlabeled = st.groups.remove(0).labels.into_iter().map(|row| UnlabeledRow {
                    uid: row.track_uid.unwrap(), name: row.name, fill_pct: row.fill_pct,
                    present: row.present, selected: row.selected, primary: row.primary,
                }).collect();
            }
            let before = draw(&ctx, &st, 440.0, vec![]).0;
            assert!(!texts(&before).iter().any(|t| t.text == "L180"));
            st.scroll_to_track = Some([180; 16]);
            let after = draw(&ctx, &st, 440.0, vec![]).0;
            let painted = texts(&after);
            let target = painted.iter().find(|t| t.text == "L180").expect("UID target painted");
            assert!(target.clip.contains_rect(target.rect));
        }
    }

    #[test]
    fn headless_rows_keep_red_absence_separate_from_selection_and_clip_names() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut st = state(5);
        st.groups[0].labels[3].name = "R03".into();
        st.groups[0].labels[0].name = "A_very_long_marker_name_abcdefghijklmnopqrstuvwxyz".into();
        let (output, _) = draw(&ctx, &st, 440.0, vec![]);
        let labels = texts(&output);
        let find = |name: &str| {
            labels
                .iter()
                .find(|item| item.text == name)
                .unwrap_or_else(|| panic!("missing {name}"))
        };
        assert_eq!(find("L02").color, theme::LABEL_ABSENT);
        assert_eq!(find("Unlabeled 99").color, theme::LABEL_ABSENT);
        assert_eq!(find("R03").color, theme::LABEL_TRACKED);
        assert!(
            (find("R03").rect.top()
                - find("A_very_long_marker_name_abcdefghijklmnopqrstuvwxyz")
                    .rect
                    .top())
            .abs()
                < 0.5
        );
        let long = find("A_very_long_marker_name_abcdefghijklmnopqrstuvwxyz");
        assert!(long.elided && long.rect.right() <= long.clip.right() + 0.5);
        assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == theme::SELECT_PRIMARY.gamma_multiply(0.28) && r.rect.contains(find("L02").rect.center()))));
        assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke.color == theme::ACCENT && r.rect.contains(find("L02").rect.center()))));
    }

    #[test]
    fn armed_outline_preserves_primary_secondary_and_unselected_row_backgrounds() {
        let ctx = egui::Context::default();
        let mut st = state(5);
        st.groups[0].labels[0].selected = true;
        for armed in [2, 0, 1] {
            st.armed = st.groups[0].labels[armed].key;
            let out = draw(&ctx, &st, 440.0, vec![]).0;
            let painted = texts(&out);
            for (index, background) in [(0, theme::SELECT_SECONDARY.gamma_multiply(0.22)), (2, theme::SELECT_PRIMARY.gamma_multiply(0.28))] {
                let name = format!("L{index:02}");
                let center = painted.iter().find(|t| t.text == name).unwrap().rect.center();
                assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == background && r.rect.contains(center))));
            }
            let name = format!("L{armed:02}");
            let center = painted.iter().find(|t| t.text == name).unwrap().rect.center();
            assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke.color == theme::ACCENT && r.rect.contains(center))));
        }
    }

    #[test]
    fn group_totals_include_declarations_and_global_presence_counts_actual_tracks() {
        let ctx = egui::Context::default();
        let mut st = state(5);
        st.groups[0].labels[4].track_uid = None;
        st.groups[0].labels[4].present = false;
        let out = draw(&ctx, &st, 440.0, vec![]).0;
        let painted = texts(&out);
        for coverage in ["5", "3 / 5 at frame 0"] {
            assert!(painted.iter().any(|t| t.text == coverage), "missing {coverage}");
        }
        assert!(!painted.iter().any(|t| t.text == "3 / 4"));
    }

    #[test]
    fn headless_clicks_return_stable_ids() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let st = state(5);
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        assert_eq!(
            click(&ctx, &st, "L03", ctrl, PointerButton::Primary),
            Some(LabelingAction::SelectTracks {
                list: MarkerList::Named, uid: Some([3; 16]), gesture: SelectionGesture::Toggle
            })
        );
        assert_eq!(
            click(
                &ctx,
                &st,
                "Unlabeled 99",
                Modifiers::NONE,
                PointerButton::Primary
            ),
            Some(LabelingAction::SelectUnlabeled {
                uid: [99; 16],
                additive: false
            })
        );
        assert_eq!(
            click(&ctx, &st, "L03", Modifiers::NONE, PointerButton::Secondary),
            None,
            "opening the menu keeps the 3D source selected"
        );

    }

    #[test]
    fn every_modifier_row_click_is_selection_only_in_quicklabel_mode() {
        let ctx = egui::Context::default();
        let mut st = state(5);
        st.mode = LabelingMode::QuickLabel;
        let ctrl = Modifiers { ctrl: true, ..Default::default() };
        let shift = Modifiers { shift: true, ..Default::default() };
        let ctrl_shift = Modifiers { ctrl: true, shift: true, ..Default::default() };
        let alt = Modifiers { alt: true, ..Default::default() };
        for (modifiers, gesture) in [(ctrl, SelectionGesture::Toggle), (shift, SelectionGesture::Range { additive: false }), (ctrl_shift, SelectionGesture::Range { additive: true }), (alt, SelectionGesture::Plain)] {
            assert_eq!(click(&ctx, &st, "L03", modifiers, PointerButton::Primary), Some(LabelingAction::SelectTracks { list: MarkerList::Named, uid: Some([3; 16]), gesture }));
            assert_eq!(click(&ctx, &st, "Unlabeled 99", modifiers, PointerButton::Primary), Some(LabelingAction::SelectTracks { list: MarkerList::Unlabeled, uid: Some([99; 16]), gesture }));
        }
        st.groups[0].labels[3].track_uid = None;
        st.groups[0].labels[3].has_samples = false;
        assert_eq!(click(&ctx, &st, "L03", shift, PointerButton::Primary), Some(LabelingAction::SelectTracks { list: MarkerList::Named, uid: None, gesture: SelectionGesture::Range { additive: false } }));
    }

    #[test]
    fn duplicate_display_names_select_the_clicked_uid_and_slot() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut st = state(4);
        st.groups[0].labels[0].name = "Same name".into();
        st.groups[0].labels[2].name = "Same name".into();
        let (output, _) = draw(&ctx, &st, 440.0, vec![]);
        let painted = texts(&output);
        let mut same: Vec<_> = painted.iter().filter(|t| t.text == "Same name").collect();
        same.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
        assert_eq!(same.len(), 2);
        let at = same[1].rect.center();
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        draw(&ctx, &st, 440.0, vec![Event::PointerMoved(at)]);
        draw(&ctx, &st, 440.0, vec![button(true)]);
        let action = draw(&ctx, &st, 440.0, vec![button(false)]).1;
        assert_eq!(
            action,
            Some(LabelingAction::SelectLabel {
                key: st.groups[0].labels[2].key,
                track_uid: Some([2; 16]),
                additive: false
            })
        );
    }

    #[test]
    fn unknown_membership_is_selected_by_uid_without_inventing_a_label() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut st = state(0);
        let mut unknown = label(42, true);
        unknown.key = None;
        unknown.name = "Unknown membership".into();
        st.groups = vec![LabelGroup {
            id: 2,
            asset_uid: None,
            order_scope: None,
            title: "Unknown".into(),
            collapsed: false,
            labels: vec![unknown],
        }];
        assert_eq!(
            click(
                &ctx,
                &st,
                "Unknown membership",
                Modifiers::NONE,
                PointerButton::Primary
            ),
            Some(LabelingAction::SelectLabel {
                key: None,
                track_uid: Some([42; 16]),
                additive: false
            })
        );
        st.asset_filter = Some([7; 16]);
        assert!(list_rows(&st, 2).is_empty());
    }

    #[test]
    fn scroll_to_a_right_column_label_keeps_the_target_visible() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut st = state(200);
        let before = draw(&ctx, &st, 440.0, vec![]).0;
        assert!(!texts(&before).iter().any(|item| item.text == "L180"));
        st.scroll_to = st.groups[0].labels[180].key;
        let after = draw(&ctx, &st, 440.0, vec![]).0;
        let labels = texts(&after);
        let target = labels
            .iter()
            .find(|item| item.text == "L180")
            .expect("target row was painted");
        assert!(target.clip.contains_rect(target.rect));
        assert!(
            labels
                .iter()
                .filter(|item| item.text.starts_with('L') && item.text.len() == 4)
                .count()
                < 60
        );
    }

    #[test]
    fn narrow_and_wide_headless_layouts_paint_the_expected_label_columns() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut st = state(5);
        st.groups[0].labels[3].name = "R03".into();
        let narrow = draw(&ctx, &st, 260.0, vec![]).0;
        let items = texts(&narrow);
        assert_eq!(items.iter().filter(|item| item.text == "Label").count(), 1);
        let first = items.iter().find(|item| item.text == "L00").unwrap();
        let last = items.iter().find(|item| item.text == "L04").unwrap();
        assert!((first.rect.left() - last.rect.left()).abs() < 0.5);
        assert!(first.rect.top() < last.rect.top());
        let wide = draw(&ctx, &st, 440.0, vec![]).0;
        let items = texts(&wide);
        assert_eq!(items.iter().filter(|item| item.text == "Label").count(), 2);
        let left = items.iter().find(|item| item.text == "L00").unwrap();
        let right = items.iter().find(|item| item.text == "R03").unwrap();
        assert!((left.rect.top() - right.rect.top()).abs() < 0.5);
        assert!(right.rect.left() > left.rect.right());
    }

    #[test]
    fn quicklabel_button_toggles_both_ways() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut st = state(5);
        assert_eq!(
            click(&ctx, &st, "QuickLabel  Q", Modifiers::NONE, PointerButton::Primary),
            Some(LabelingAction::SetMode(LabelingMode::QuickLabel))
        );
        st.mode = LabelingMode::QuickLabel;
        assert_eq!(
            click(&ctx, &st, "QuickLabel  Q", Modifiers::NONE, PointerButton::Primary),
            Some(LabelingAction::SetMode(LabelingMode::Select))
        );
    }

    #[test]
    fn selected_row_context_menu_preserves_selection_and_emits_unlabel() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut st = state(5);
        st.selected_labeled_count = 2;
        st.groups[0].labels[0].selected = true;
        assert_eq!(
            click(&ctx, &st, "L02", Modifiers::NONE, PointerButton::Secondary),
            None
        );
        let out = draw(&ctx, &st, 440.0, vec![]).0;
        let painted = texts(&out);
        let at = painted.iter().find(|item| item.text == "Unlabel Marker(s)").unwrap().rect.center();
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        draw(&ctx, &st, 440.0, vec![Event::PointerMoved(at)]);
        draw(&ctx, &st, 440.0, vec![button(true)]);
        assert_eq!(
            draw(&ctx, &st, 440.0, vec![button(false)]).1,
            Some(LabelingAction::Unlabel)
        );
    }

    #[test]
    // live2 §5
    fn live2_remove_only_on_free_row() {
        for name in ["L02", "Unlabeled 99"] {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let mut st = state(5);
            st.groups[0].labels[0].selected = true;
            st.unlabeled[0].selected = true;
            assert_eq!(click(&ctx, &st, name, Modifiers::NONE, PointerButton::Secondary), None);
            let output = draw(&ctx, &st, 440.0, vec![]).0;
            let at = texts(&output).iter().find(|item| item.text == "Remove Marker").unwrap().rect.center();
            let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            draw(&ctx, &st, 440.0, vec![Event::PointerMoved(at)]);
            draw(&ctx, &st, 440.0, vec![button(true)]);
            assert_eq!(draw(&ctx, &st, 440.0, vec![button(false)]).1, (name != "L02").then_some(LabelingAction::RemoveMarker));
        }
    }

    #[test]
    fn pane1214_controls_probe07_and_live2_section9() {
        let ctx = egui::Context::default();
        let st = state(5);
        let press = |name| click(&ctx, &st, name, Modifiers::NONE, PointerButton::Primary);
        assert_eq!(press("←"), Some(LabelingAction::SetBackward(false)));
        assert_eq!(press("→"), Some(LabelingAction::SetForward(false)));
        assert_eq!(press("Link to 3D Selection"), Some(LabelingAction::SetLinkTo3d(true)));
        assert_eq!(st.increment, IncrementMode::Next);
        press("Increment");
        let menu = texts(&draw(&ctx, &st, 440.0, vec![]).0);
        for name in ["Do not increment after labeling", "Go to next label", "Go to next unlabeled marker"] {
            assert!(menu.iter().any(|t| t.text == name), "{name}");
        }
        assert_eq!(press("Go to next unlabeled marker"), Some(LabelingAction::SetIncrement(IncrementMode::NextMissing)));
    }

    #[test]
    fn pane1214_range_probe01() {
        let ctx = egui::Context::default();
        let st = state(5);
        let pane = texts(&draw(&ctx, &st, 440.0, vec![]).0);
        let summary = pane.iter().find(|t| t.text.starts_with("Labeling Range")).unwrap();
        assert!(summary.text.contains("Selected/All") && summary.text.contains("Max Gap"));
        let top = |items: &[Painted]| items.iter().find(|t| t.text == "L00").unwrap().rect.top();
        let before = top(&pane);
        click_at(&ctx, &st, summary.rect.center(), Modifiers::NONE, PointerButton::Primary);
        let pane = texts(&draw(&ctx, &st, 440., vec![]).0);
        assert_eq!(before, top(&pane));
        for name in ["Selected/All", "Fragment/Spike", "Max Spike", "Max Gap"] {
            assert!(pane.iter().any(|t| t.text == name), "{name}");
        }
        assert!(click(&ctx, &st, "Fragment/Spike", Modifiers::NONE, PointerButton::Primary).is_some());
    }

    #[test]
    fn headless_snapshot_uses_the_existing_cpu_painter() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let (output, _) = draw(&ctx, &state(20), 440.0, vec![]);
        let labels = texts(&output);
        for name in [
            "QuickLabel  Q",
            "Unlabel  Shift+D",
            "Link to 3D Selection",
            "Unlabeled Markers",
        ] {
            assert!(
                labels.iter().any(|item| item.text == name),
                "missing {name}"
            );
        }
        save_snapshot(&ctx, output);
    }

    #[test]
    fn mode_buttons_and_search_fit_the_default_dock_width() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let st = state(5);
        // The central panel's padding is 8 pt on each side.
        let geometry = |enabled| {
            let (out, _) = draw_with_reorder(&ctx, &st, 376.0 + 16.0, vec![],
                Reorder { enabled, ..Default::default() });
            let painted = texts(&out);
            let at = |text| painted.iter().find(|item| item.text == text)
                .unwrap_or_else(|| panic!("missing {text}")).rect;
            let mode = if enabled { "Reorder: On" } else { "Reorder: Off" };
            assert!((at("QuickLabel  Q").center().y - at(mode).center().y).abs() < 1.0);
            let control = if enabled { "Search" } else { "Link to 3D Selection" };
            assert!((at("Selected").center().y - at(control).center().y).abs() < 2.0,
                "{control} {:?} vs {:?}", at(control), at("Selected"));
            assert!(at(control).left() > at("All").right());
            assert!(at(control).top() > at("4 / 5 at frame 0").bottom());
            assert_eq!(painted.iter().any(|item| item.text == "Search"), enabled);
            assert!(at(mode).right() <= 376.0);
            for hidden in ["A Prev", "S Next", "Back", "Fwd",
                "Pattern target", "selected (", "Undo", "Redo"] {
                assert!(!painted.iter().any(|item| item.text.contains(hidden)), "unexpected {hidden}");
            }
            assert_eq!(painted.iter().any(|item| item.text == "Done"), enabled);
            let grip_dots = out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Circle(c)
                if c.radius == 0.85 && c.center.y >= at("L00").top() - 4.0)).count();
            assert_eq!(grip_dots, if enabled { 30 } else { 0 });
            at("L00").left()
        };
        let off_name = geometry(false);
        let on_name = geometry(true);
        assert!((on_name - off_name - 16.0).abs() < 1.0);
    }

    #[test]
    fn group_header_separates_the_total_from_the_title_even_with_search() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut st = state(39);
        st.groups[0].title = "Asset · Conventional Full Body (39)".into();
        st.groups[0].labels[2].track_uid = None;
        st.filter = "L01".into();
        for (title, second_asset) in [
            ("Conventional Full Body", false),
            ("Asset · Conventional Full Body", true),
        ] {
            if second_asset {
                st.assets.push(AssetChoice { uid: [8; 16], name: "Second".into() });
                st.asset_filter = Some([7; 16]);
            }
            let (out, _) = draw(&ctx, &st, 511.0 + 16.0, vec![]);
            let painted = texts(&out);
            let at = |text| painted.iter().find(|item| item.text == text)
                .unwrap_or_else(|| panic!("missing {text}")).rect;
            assert!((at(title).center().y - at("39").center().y).abs() < 2.0);
            let header_right = painted.iter().filter(|item| item.text == "%"
                && (item.rect.center().y - at("Label").center().y).abs() < 1.0)
                .map(|item| item.rect.right()).fold(0.0, f32::max);
            assert!((at("39").right() - header_right).abs() < 1.0, "{:?} vs {header_right}", at("39"));
            assert!(at("39").left() > at(title).right());
            assert!(!painted.iter().any(|item| item.text.contains("(39)")));
            assert!(painted.iter().any(|item| item.text == "38 / 39 at frame 0"));
        }
    }

    #[test]
    fn disabled_unlabel_reason_is_visible_only_on_hover() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        ctx.style_mut(|style| style.interaction.tooltip_delay = 0.0);
        let mut st = state(5);
        st.blocked_reason = Some("편집 작업이 끝날 때까지 기다려 주세요.".into());
        let why = st.unlabel_reason().unwrap();
        let (out, _) = draw(&ctx, &st, 440.0, vec![]);
        let painted = texts(&out);
        assert!(!painted.iter().any(|item| item.text == why));
        let pos = painted.iter().find(|item| item.text == "Unlabel  Shift+D").unwrap().rect.center();
        draw(&ctx, &st, 440.0, vec![Event::PointerMoved(pos)]);
        let (out, _) = draw(&ctx, &st, 440.0, vec![]);
        assert!(texts(&out).iter().any(|item| item.text == why));
    }

}

#[cfg(test)]
mod labels_tests;
