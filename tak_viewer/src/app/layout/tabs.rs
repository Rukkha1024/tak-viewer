//! Whole-layout tabs (approved feedback 16–18 in the v2 UI feedback).
//!
//! This module owns names, order, selection and the mixed close history. `L` is a whole
//! 3D layout; `V` is one closed view. Neither needs to be cloned. The caller owns loading,
//! dirty-file confirmation, global shortcuts, persistence and swapping the active layout.
//! `TabStrip` only emits actions, so clicking a close button cannot bypass confirmation.

use eframe::egui::{self, Color32, Key, Modifiers, PointerButton, Rect, Sense, Stroke};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, VecDeque};

mod wheel;

pub type TabId = u64;
pub const MAX_CLOSED: usize = 20;
pub const TAB_STRIP_HEIGHT: f32 = 32.0;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayoutTab<L> {
    pub id: TabId,
    /// A layout name, independent of its files and of the active view.
    pub name: String,
    pub layout: L,
}

#[derive(Debug)]
pub struct ClosedTab<L> {
    pub tab: LayoutTab<L>,
    /// Original position in the top-level tab strip.
    pub index: usize,
}

#[derive(Debug)]
pub enum ClosedItem<L, V> {
    Tab(ClosedTab<L>),
    View {
        tab_id: TabId,
        index: usize,
        view: V,
    },
    /// One gesture; nested runtimes remain available to ordinary undo and worker handoff.
    Batch { id: u64, items: Vec<ClosedItem<L, V>> },
}

impl<L, V> ClosedItem<L, V> {
    fn refers_to_tab(&self, id: TabId) -> bool {
        match self {
            Self::Tab(tab) => tab.tab.id == id,
            Self::View { tab_id, .. } => *tab_id == id,
            Self::Batch { items, .. } => items.iter().any(|item| item.refers_to_tab(id)),
        }
    }
    fn leaves(&self) -> Box<dyn DoubleEndedIterator<Item = &Self> + '_> {
        match self {
            Self::Batch { items, .. } => Box::new(items.iter().flat_map(Self::leaves)),
            _ => Box::new(std::iter::once(self)),
        }
    }
    fn leaves_mut(&mut self) -> Box<dyn DoubleEndedIterator<Item = &mut Self> + '_> {
        match self {
            Self::Batch { items, .. } => Box::new(items.iter_mut().flat_map(Self::leaves_mut)),
            _ => Box::new(std::iter::once(self)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameError {
    Empty,
    Duplicate,
    MissingTab,
}

impl RenameError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Empty => "탭 이름을 입력해 주세요.",
            Self::Duplicate => "같은 이름의 탭이 있어요.",
            Self::MissingTab => "이미 닫힌 탭이에요.",
        }
    }
}

/// The history is deliberately not serialized. Taking and remembering a closed item are
/// separate operations: `remember_closed` returns an eviction so large resources can be
/// released by the caller away from the drawing thread.
#[derive(Debug)]
pub struct TabModel<L, V = ()> {
    tabs: Vec<LayoutTab<L>>,
    active: Option<TabId>,
    next_id: TabId,
    closed: VecDeque<ClosedItem<L, V>>,
    recording_batch: bool,
    /// Payload changes are events. The app indexes these layouts once, never by a frame scan.
    dirty_payloads: BTreeSet<TabId>,
    payload_versions: HashMap<TabId, u64>,
    payload_clock: u64,
}

impl<L, V> Default for TabModel<L, V> {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            active: None,
            next_id: 1,
            closed: VecDeque::new(),
            recording_batch: false,
            dirty_payloads: BTreeSet::new(),
            payload_versions: HashMap::new(),
            payload_clock: 0,
        }
    }
}

impl<L, V> TabModel<L, V> {
    pub fn new(layout: L) -> Self {
        let mut model = Self::default();
        model.add(layout);
        model
    }

    pub fn tabs(&self) -> &[LayoutTab<L>] {
        &self.tabs
    }

    /// Change layout payloads here; use the model methods for names, ids and order.
    pub fn tabs_mut(&mut self) -> &mut [LayoutTab<L>] {
        for id in self.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>() { self.invalidate_payload(id); }
        &mut self.tabs
    }

    pub fn tab(&self, id: TabId) -> Option<&LayoutTab<L>> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    pub fn tab_mut(&mut self, id: TabId) -> Option<&mut LayoutTab<L>> {
        self.invalidate_payload(id);
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    fn invalidate_payload(&mut self, id: TabId) {
        self.dirty_payloads.insert(id);
        self.payload_clock = self.payload_clock.wrapping_add(1);
        self.payload_versions.insert(id, self.payload_clock);
    }

    pub(in crate::app) fn payload_version(&self, id: TabId) -> u64 {
        self.payload_versions.get(&id).copied().unwrap_or(0)
    }

    pub fn take_dirty_payloads(&mut self) -> BTreeSet<TabId> {
        std::mem::take(&mut self.dirty_payloads)
    }

    pub(in crate::app) fn dirty_payloads(&self) -> &BTreeSet<TabId> { &self.dirty_payloads }

    /// A scheduler visit updates its own pending entry before returning. Other callers must
    /// use tab_mut/tabs_mut so work transferred into an idle hidden layout cannot be missed.
    pub(in crate::app) fn work_payload_mut(&mut self, id: TabId) -> Option<&mut LayoutTab<L>> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    pub fn active_id(&self) -> Option<TabId> {
        self.active
    }

    pub fn active(&self) -> Option<&LayoutTab<L>> {
        self.active.and_then(|id| self.tab(id))
    }

    pub fn active_mut(&mut self) -> Option<&mut LayoutTab<L>> {
        self.active.and_then(|id| self.tab_mut(id))
    }

    pub fn activate(&mut self, id: TabId) -> bool {
        if self.active == Some(id) || self.tab(id).is_none() {
            return false;
        }
        self.active = Some(id);
        true
    }

    /// Select in visual order, wrapping at either end. Empty models stay empty.
    pub fn next(&mut self) -> Option<TabId> {
        self.step(1)
    }

    pub fn previous(&mut self) -> Option<TabId> {
        self.step(-1)
    }

    fn step(&mut self, direction: isize) -> Option<TabId> {
        if self.tabs.is_empty() {
            return None;
        }
        let current = self.tabs.iter().position(|tab| Some(tab.id) == self.active);
        let index = match current {
            Some(index) => {
                (index as isize + direction).rem_euclid(self.tabs.len() as isize) as usize
            }
            None if direction < 0 => self.tabs.len() - 1,
            None => 0,
        };
        self.active = Some(self.tabs[index].id);
        self.active
    }

    /// The caller supplies a fresh empty layout; this never copies the active one.
    pub fn add(&mut self, layout: L) -> TabId {
        let id = self.allocate_id();
        let name = self.unused_name();
        self.tabs.push(LayoutTab { id, name, layout });
        self.invalidate_payload(id);
        self.active = Some(id);
        id
    }

    /// Only live names reserve a number. `tab1`, `tab3` therefore yield `tab2`.
    pub fn unused_name(&self) -> String {
        for number in 1_u64.. {
            let candidate = format!("tab{number}");
            if !self.tabs.iter().any(|tab| tab.name == candidate) {
                return candidate;
            }
        }
        unreachable!("there cannot be u64::MAX live tabs")
    }

    fn allocate_id(&mut self) -> TabId {
        loop {
            let id = self.next_id;
            self.next_id = self.next_id.wrapping_add(1).max(1);
            let live = self.tabs.iter().any(|tab| tab.id == id);
            // A closed view still refers to its owning tab, even after its tab is evicted.
            let remembered = self.closed.iter().any(|item| match item {
                ClosedItem::Tab(tab) => tab.tab.id == id,
                ClosedItem::View { tab_id, .. } => *tab_id == id,
                ClosedItem::Batch { items, .. } => items.iter().any(|item| item.refers_to_tab(id)),
            });
            if !live && !remembered {
                return id;
            }
        }
    }

    /// Whitespace-only is empty. Otherwise preserve spelling verbatim and compare exact
    /// names (case-sensitive); layout names have no filesystem-name restrictions.
    pub fn validate_name(&self, id: TabId, name: &str) -> Result<(), RenameError> {
        if self.tab(id).is_none() {
            return Err(RenameError::MissingTab);
        }
        if name.trim().is_empty() {
            return Err(RenameError::Empty);
        }
        if self.tabs.iter().any(|tab| tab.id != id && tab.name == name) {
            return Err(RenameError::Duplicate);
        }
        Ok(())
    }

    /// `Ok(false)` means the spelling did not change, so no undo action is needed.
    pub fn rename(&mut self, id: TabId, name: &str) -> Result<bool, RenameError> {
        self.validate_name(id, name)?;
        let tab = self.tab_mut(id).expect("validated tab exists");
        if tab.name == name {
            return Ok(false);
        }
        tab.name = name.to_owned();
        Ok(true)
    }

    /// `to_index` is the final index after moving, not the insertion gap before removal.
    pub fn move_tab(&mut self, id: TabId, to_index: usize) -> bool {
        let Some(from) = self.tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        let to = to_index.min(self.tabs.len() - 1);
        if from == to {
            return false;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.invalidate_payload(id);
        true
    }

    /// Call after dirty-file confirmation. No payload is dropped or cloned here.
    /// The right neighbor becomes active, or the left neighbor when closing the last one.
    pub fn take_tab(&mut self, id: TabId) -> Option<ClosedTab<L>> {
        let index = self.tabs.iter().position(|tab| tab.id == id)?;
        let tab = self.tabs.remove(index);
        self.invalidate_payload(id);
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(index.min(self.tabs.len().saturating_sub(1)))
                .map(|tab| tab.id);
        }
        Some(ClosedTab { tab, index })
    }

    /// Restore the payload and its old position, selecting the restored tab. A name newly
    /// reused by another live tab gets the smallest unused default. An id collision also
    /// receives a fresh id; the returned id is the one the caller should use afterwards.
    pub fn restore_tab(&mut self, mut closed: ClosedTab<L>) -> TabId {
        if self.tab(closed.tab.id).is_some() {
            closed.tab.id = self.allocate_id();
        }
        if closed.tab.name.trim().is_empty()
            || self.tabs.iter().any(|tab| tab.name == closed.tab.name)
        {
            closed.tab.name = self.unused_name();
        }
        let id = closed.tab.id;
        self.next_id = self.next_id.max(id.saturating_add(1));
        self.tabs
            .insert(closed.index.min(self.tabs.len()), closed.tab);
        self.active = Some(id);
        self.invalidate_payload(id);
        id
    }

    /// Newest at the back. Return the oldest overflow item for off-thread disposal.
    #[must_use = "release an evicted layout/view away from the UI thread"]
    pub fn remember_closed(&mut self, item: ClosedItem<L, V>) -> Option<ClosedItem<L, V>> {
        self.closed.push_back(item);
        if !self.recording_batch && self.closed.len() > MAX_CLOSED {
            self.closed.pop_front()
        } else {
            None
        }
    }

    #[must_use = "release an evicted layout/view away from the UI thread"]
    pub fn record_closed_view(
        &mut self,
        tab_id: TabId,
        index: usize,
        view: V,
    ) -> Option<ClosedItem<L, V>> {
        self.remember_closed(ClosedItem::View {
            tab_id,
            index,
            view,
        })
    }

    /// One call takes exactly one closed view or whole tab, newest first. The app checks
    /// file limits and restores a view's containing tab/layout before consuming this item.
    pub fn pop_closed(&mut self) -> Option<ClosedItem<L, V>> {
        self.closed.pop_back()
    }

    pub fn last_closed(&self) -> Option<&ClosedItem<L, V>> {
        self.closed.back()
    }

    /// Leaf runtimes, oldest to newest. Batches remain one top-level recent entry.
    pub fn closed_items(&self) -> impl DoubleEndedIterator<Item = &ClosedItem<L, V>> {
        self.closed.iter().flat_map(ClosedItem::leaves)
    }

    pub fn closed_items_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut ClosedItem<L, V>> {
        self.closed.iter_mut().flat_map(ClosedItem::leaves_mut)
    }

    pub fn has_closed_tab(&self, id: TabId) -> bool {
        self.closed_items().any(|item| matches!(item, ClosedItem::Tab(closed) if closed.tab.id == id))
    }

    pub fn take_closed_tab(&mut self, id: TabId) -> Option<ClosedTab<L>> {
        match self.take_closed_where(|item| matches!(item, ClosedItem::Tab(closed) if closed.tab.id == id))? {
            ClosedItem::Tab(tab) => Some(tab),
            _ => unreachable!("predicate only matches tabs"),
        }
    }

    pub fn has_closed_view(&self, tab_id: TabId, index: usize) -> bool {
        self.closed_items().any(|item| matches!(item, ClosedItem::View { tab_id: owner, index: slot, .. } if *owner == tab_id && *slot == index))
    }

    pub fn take_closed_view(&mut self, tab_id: TabId, index: usize) -> Option<ClosedItem<L, V>> {
        self.take_closed_where(|item| matches!(item, ClosedItem::View { tab_id: owner, index: slot, .. } if *owner == tab_id && *slot == index))
    }

    pub fn take_closed_where(&mut self, mut matches: impl FnMut(&ClosedItem<L, V>) -> bool) -> Option<ClosedItem<L, V>> {
        fn take<L, V>(items: &mut Vec<ClosedItem<L, V>>, matches: &mut impl FnMut(&ClosedItem<L, V>) -> bool) -> Option<ClosedItem<L, V>> {
            for index in (0..items.len()).rev() {
                if matches(&items[index]) { return Some(items.remove(index)); }
                if let ClosedItem::Batch { items: nested, .. } = &mut items[index] {
                    if let Some(found) = take(nested, matches) {
                        if nested.is_empty() { items.remove(index); }
                        return Some(found);
                    }
                }
            }
            None
        }
        for index in (0..self.closed.len()).rev() {
            if matches(&self.closed[index]) { return self.closed.remove(index); }
            if let ClosedItem::Batch { items, .. } = &mut self.closed[index] {
                if let Some(found) = take(items, &mut matches) {
                    if items.is_empty() { self.closed.remove(index); }
                    return Some(found);
                }
            }
        }
        None
    }

    /// Coalesce newly closed runtimes without evicting an older recent entry mid-gesture.
    pub fn take_recent_items(&mut self) -> VecDeque<ClosedItem<L, V>> { self.recording_batch = true; std::mem::take(&mut self.closed) }
    pub fn put_recent_items(&mut self, items: VecDeque<ClosedItem<L, V>>) { self.closed = items; self.recording_batch = false; }

    pub(in crate::app) fn recent_batch_ids(&self) -> BTreeSet<u64> {
        self.closed.iter().filter_map(|item| match item { ClosedItem::Batch { id, .. } => Some(*id), _ => None }).collect()
    }

    pub fn closed_len(&self) -> usize {
        self.closed.len()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabAction {
    New,
    Activate(TabId),
    Close(TabId),
    Rename {
        id: TabId,
        name: String,
    },
    /// Destination is the final index, as in `TabModel::move_tab`.
    Move {
        id: TabId,
        to_index: usize,
    },
}

#[derive(Debug)]
struct RenameState {
    id: TabId,
    text: String,
    error: Option<RenameError>,
    select_all: bool,
    input_id: Option<egui::Id>,
}

/// Standalone egui 0.29 tab strip; draw in the center editor region, above the 3D layout.
/// Global Ctrl+T/Tab/Shift+Tab/Shift+T and dirty transitions belong to the caller. Suppress
/// other app keyboard shortcuts while `is_renaming()` (including the first F2 frame).
#[derive(Default, Debug)]
pub struct TabStrip {
    rename: Option<RenameState>,
    dragging: Option<TabId>,
    last_active: Option<TabId>,
    pub(in crate::app) wheel: wheel::TabWheel,
}

fn consume_plain_key(ui: &egui::Ui, key: Key) -> bool {
    // egui's consume_key permits extra Shift/Alt; app shortcuts require exact modifiers.
    ui.input_mut(|input| {
        let mut consumed = false;
        input.events.retain(|event| {
            let matches = matches!(event, egui::Event::Key { key: event_key, pressed: true, modifiers, .. } if *event_key == key && *modifiers == Modifiers::NONE);
            consumed |= matches;
            !matches
        });
        consumed
    })
}

impl TabStrip {
    pub fn is_renaming(&self) -> bool {
        self.rename.is_some()
    }

    pub fn cancel_rename(&mut self) {
        self.rename = None;
    }

    pub fn begin_rename<L, V>(&mut self, model: &TabModel<L, V>, id: TabId) -> bool {
        let Some(tab) = model.tab(id) else {
            return false;
        };
        self.rename = Some(RenameState {
            id,
            text: tab.name.clone(),
            error: None,
            select_all: true,
            input_id: None,
        });
        self.dragging = None;
        true
    }

    pub fn show<L, V>(&mut self, ui: &mut egui::Ui, model: &TabModel<L, V>, rename_shortcut: bool) -> Vec<TabAction> {
        use crate::ui::theme;
        const BG: Color32 = theme::TAB_BAR_BG;
        const PLUS_HOVER: Color32 = theme::TAB_BG_INACTIVE;
        const RED: Color32 = Color32::from_rgb(0xf0, 0x5a, 0x5a);

        if self
            .rename
            .as_ref()
            .is_some_and(|rename| model.tab(rename.id).is_none())
        {
            self.rename = None;
        }
        if rename_shortcut && ui.is_enabled()
            && self.rename.is_none()
            && !ui.ctx().wants_keyboard_input()
            && !ui.memory(|memory| memory.any_popup_open())
            && consume_plain_key(ui, Key::F2)
        {
            if let Some(id) = model.active_id() {
                self.begin_rename(model, id);
            }
        }
        let cancel = ui.is_enabled() && self.rename.is_some() && consume_plain_key(ui, Key::Escape);
        let enter = ui.is_enabled() && self.rename.is_some() && consume_plain_key(ui, Key::Enter);
        if cancel {
            if let Some(rename) = self.rename.take() {
                if let Some(input_id) = rename.input_id {
                    ui.memory_mut(|memory| memory.surrender_focus(input_id));
                }
            }
        }

        let show_error = self
            .rename
            .as_ref()
            .and_then(|rename| rename.error)
            .is_some();
        let height = TAB_STRIP_HEIGHT + if show_error { 26.0 } else { 0.0 };
        let (outer, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::hover());
        let bar = Rect::from_min_size(outer.min, egui::vec2(outer.width(), TAB_STRIP_HEIGHT));
        ui.painter().rect_filled(outer, 0.0, BG);
        ui.painter().hline(
            bar.x_range(),
            bar.bottom() - 0.5,
            Stroke::new(1.0_f32, theme::TAB_LINE),
        );

        let mut actions = Vec::new();
        let mut context_rename = None;
        let mut confirmation = None;
        let mut field_rect = None;
        let mut drawn = Vec::with_capacity(model.tabs().len());
        let mut rename = self.rename.take();
        let scroll_to_active = self.last_active != model.active_id();
        self.last_active = model.active_id();
        // An explicit tab switch or rename start takes priority over a coasting wheel.
        if scroll_to_active || rename.as_ref().is_some_and(|field| field.select_all) {
            self.wheel.stop_gesture();
        }
        let mut bar_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar)
                .id_salt("whole_layout_tabs"),
        );
        {
            self.wheel
                .show(&mut bar_ui, bar, |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.horizontal(|ui| {
                        for tab in model.tabs() {
                            let active = model.active_id() == Some(tab.id);
                            let editing = rename.as_ref().is_some_and(|rename| rename.id == tab.id);
                            let mut font = egui::TextStyle::Button.resolve(ui.style());
                            font.family = crate::ui::theme::title_family(ui.ctx());
                            let text_width = ui.fonts(|fonts| {
                                fonts
                                    .layout_no_wrap(tab.name.clone(), font.clone(), Color32::WHITE)
                                    .size()
                                    .x
                            });
                            let width = (text_width + 52.0).clamp(112.0, 260.0);
                            let (rect, chip) = ui.allocate_exact_size(
                                egui::vec2(width, TAB_STRIP_HEIGHT),
                                Sense::click(),
                            );
                            drawn.push((tab.id, rect));
                            ui.painter().vline(
                                rect.right() - 0.5,
                                (rect.center().y - theme::LAYOUT_TAB_DIVIDER_H / 2.0)..=(rect.center().y + theme::LAYOUT_TAB_DIVIDER_H / 2.0),
                                Stroke::new(1.0_f32, theme::TAB_LINE),
                            );
                            if active {
                                ui.painter().rect_filled(
                                    Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - theme::TAB_UNDERLINE_W), rect.max),
                                    0.0,
                                    theme::TAB_UNDERLINE,
                                );
                            }
                            // Middle-click owns the complete chip, including the name,
                            // rename field, padding and ×. Do not emit Activate first.
                            let mut middle_close = chip.clicked_by(PointerButton::Middle);
                            let close_rect = Rect::from_center_size(
                                egui::pos2(rect.right() - 16.0, rect.center().y),
                                egui::vec2(24.0, 24.0),
                            );
                            let name_rect = Rect::from_min_max(
                                rect.min + egui::vec2(10.0, 4.0),
                                egui::pos2(close_rect.left() - 3.0, rect.bottom() - 4.0),
                            );

                            if editing {
                                let rename = rename.as_mut().expect("editing tab has rename state");
                                let input_id = ui.id().with(("layout_tab_name", tab.id));
                                rename.input_id = Some(input_id);
                                let first_frame = rename.select_all;
                                let output = {
                                    let mut field_ui =
                                        ui.new_child(egui::UiBuilder::new().max_rect(name_rect));
                                    let mut output = egui::TextEdit::singleline(&mut rename.text)
                                        .id(input_id)
                                        .desired_width(name_rect.width())
                                        .margin(egui::vec2(3.0, 2.0))
                                        .show(&mut field_ui);
                                    if first_frame {
                                        output.response.request_focus();
                                        output.response.scroll_to_me(Some(egui::Align::Center));
                                        output.state.cursor.set_char_range(Some(
                                            egui::text::CCursorRange::two(
                                                egui::text::CCursor::new(0),
                                                egui::text::CCursor::new(
                                                    rename.text.chars().count(),
                                                ),
                                            ),
                                        ));
                                        output.state.store(ui.ctx(), output.response.id);
                                    }
                                    output.response
                                };
                                middle_close |= output.clicked_by(PointerButton::Middle);
                                rename.select_all = false;
                                if output.changed() {
                                    rename.error = model.validate_name(tab.id, &rename.text).err();
                                }
                                if enter || (!first_frame && output.clicked_elsewhere()) {
                                    confirmation = Some(tab.id);
                                }
                                if rename.error.is_some() {
                                    ui.painter().rect_stroke(
                                        output.rect,
                                        0.0,
                                        Stroke::new(1.0, RED),
                                    );
                                }
                                field_rect = Some(output.rect);
                            } else {
                                let hit = Rect::from_min_max(
                                    rect.min,
                                    egui::pos2(close_rect.left() - 1.0, rect.bottom()),
                                );
                                let response = ui.interact(
                                    hit,
                                    ui.id().with(("layout_tab", tab.id)),
                                    Sense::click_and_drag(),
                                );
                                let galley = ui.fonts(|fonts| {
                                    let mut job = egui::text::LayoutJob::simple_singleline(
                                        tab.name.clone(),
                                        font,
                                        if active {
                                            theme::TAB_TEXT_ACTIVE
                                        } else if response.hovered() {
                                            theme::TEXT
                                        } else {
                                            theme::TAB_TEXT_DIM
                                        },
                                    );
                                    job.wrap.max_width = name_rect.width();
                                    job.wrap.max_rows = 1;
                                    fonts.layout_job(job)
                                });
                                ui.painter().galley(
                                    egui::pos2(
                                        name_rect.left(),
                                        rect.center().y - galley.size().y * 0.5,
                                    ),
                                    galley,
                                    Color32::WHITE,
                                );
                                middle_close |= response.clicked_by(PointerButton::Middle);
                                if response.clicked() {
                                    actions.push(TabAction::Activate(tab.id));
                                }
                                if response.drag_started_by(PointerButton::Primary) {
                                    self.dragging = Some(tab.id);
                                }
                                response.context_menu(|ui| {
                                    if ui.button("Rename").clicked() {
                                        actions.push(TabAction::Activate(tab.id));
                                        context_rename = Some(tab.id);
                                        ui.close_menu();
                                    }
                                    if ui.button("Close Tab").clicked() {
                                        actions.push(TabAction::Close(tab.id));
                                        ui.close_menu();
                                    }
                                });
                                if active && scroll_to_active {
                                    response.scroll_to_me(Some(egui::Align::Center));
                                }
                            }

                            let close = ui.interact(
                                close_rect,
                                ui.id().with(("layout_tab_close", tab.id)),
                                Sense::click(),
                            );
                            if close.hovered() {
                                ui.painter().rect_filled(
                                    close_rect.shrink(3.0),
                                    3.0,
                                    Color32::from_gray(67),
                                );
                            }
                            let x = close_rect.center();
                            let stroke = Stroke::new(1.0_f32, if active || close.hovered() { theme::TEXT } else { theme::TAB_CLOSE_DIM });
                            ui.painter().line_segment(
                                [x - egui::vec2(3.0, 3.0), x + egui::vec2(3.0, 3.0)],
                                stroke,
                            );
                            ui.painter().line_segment(
                                [x + egui::vec2(-3.0, 3.0), x + egui::vec2(3.0, -3.0)],
                                stroke,
                            );
                            if close.clicked() || close.clicked_by(PointerButton::Middle) || middle_close {
                                actions.push(TabAction::Close(tab.id));
                            }
                        }
                        let (rect, response) = ui.allocate_exact_size(
                            egui::vec2(34.0, TAB_STRIP_HEIGHT),
                            Sense::click(),
                        );
                        if response.hovered() {
                            ui.painter().rect_filled(rect, 0.0, PLUS_HOVER);
                        }
                        let p = rect.center();
                        let stroke = Stroke::new(1.0, Color32::from_gray(190));
                        ui.painter().line_segment(
                            [p - egui::vec2(5.0, 0.0), p + egui::vec2(5.0, 0.0)],
                            stroke,
                        );
                        ui.painter().line_segment(
                            [p - egui::vec2(0.0, 5.0), p + egui::vec2(0.0, 5.0)],
                            stroke,
                        );
                        if response.clicked() {
                            actions.push(TabAction::New);
                        }
                    });
                });
        }

        if let Some(id) = confirmation {
            let state = rename
                .as_mut()
                .expect("confirmation comes from the name field");
            match model.validate_name(id, &state.text) {
                Ok(()) => {
                    actions.insert(
                        0,
                        TabAction::Rename {
                            id,
                            name: state.text.clone(),
                        },
                    );
                    if let Some(input_id) = state.input_id {
                        ui.memory_mut(|memory| memory.surrender_focus(input_id));
                    }
                    rename = None;
                }
                Err(error) => {
                    state.error = Some(error);
                    if let Some(input_id) = state.input_id {
                        ui.memory_mut(|memory| memory.request_focus(input_id));
                    }
                    // Invalid names remain editable; a tab click must not abandon them.
                    actions.clear();
                }
            }
        }
        if let (Some(state), Some(field)) = (&rename, field_rect) {
            if let Some(error) = state.error {
                // This uses the parent painter: the error stays under the field and is not
                // clipped by the horizontally scrolling tab row.
                let error_rect = Rect::from_min_max(
                    egui::pos2(field.left().max(outer.left()), bar.bottom()),
                    egui::pos2(outer.right(), bar.bottom() + 26.0),
                );
                if !show_error {
                    // An error may appear while typing or confirming in this frame.
                    // Reserve its line immediately so the 3D layout cannot cover it.
                    ui.advance_cursor_after_rect(outer.union(error_rect));
                }
                ui.painter().with_clip_rect(outer.union(error_rect)).text(
                    error_rect.left_center(),
                    egui::Align2::LEFT_CENTER,
                    error.message(),
                    egui::TextStyle::Small.resolve(ui.style()),
                    RED,
                );
                if !show_error {
                    ui.ctx().request_repaint();
                }
            }
        }
        self.rename = rename;
        if let Some(id) = context_rename {
            if self.rename.is_none() {
                self.begin_rename(model, id);
            }
        }

        if let Some(id) = self.dragging {
            if let Some(pos) = ui.input(|input| input.pointer.interact_pos()) {
                if bar.contains(pos) && !drawn.is_empty() {
                    let gap = drawn
                        .iter()
                        .position(|(_, rect)| pos.x < rect.center().x)
                        .unwrap_or(drawn.len());
                    let x = drawn
                        .get(gap)
                        .map_or_else(|| drawn.last().unwrap().1.right(), |(_, rect)| rect.left());
                    ui.painter().vline(
                        x.clamp(bar.left(), bar.right().max(bar.left())),
                        bar.y_range(),
                        Stroke::new(2.0_f32, theme::ACTIVE_VIEW),
                    );
                    if ui.input(|input| input.pointer.button_released(PointerButton::Primary)) {
                        if let Some(from) = drawn.iter().position(|(tab_id, _)| *tab_id == id) {
                            let to_index = gap.saturating_sub(usize::from(gap > from));
                            if to_index != from {
                                actions.push(TabAction::Move { id, to_index });
                            }
                        }
                    }
                }
            }
            if !ui.input(|input| input.pointer.primary_down()) {
                self.dragging = None;
            }
        }
        actions
    }
}

#[cfg(test)]
mod tests;
