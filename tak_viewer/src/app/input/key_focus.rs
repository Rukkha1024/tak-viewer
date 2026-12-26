//! Destructive/list shortcuts follow the last clicked, visible UI region.
//! Resolve after drawing: even a click and Delete in one egui pass use current geometry.
use crate::app::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Target {
    #[default]
    Blocked,
    Scene(usize),
    Markers(usize),
    /// Marker curves or Tracks rows of a GRAPH cell: view, cell. Keys that edit act only while
    /// that cell shows exactly the selected markers (`edit_key_refused`).
    Graph(usize, usize),
    /// The rest of a GRAPH cell: its name row, force plate and EMG curves. Same rule, and Delete
    /// never removes marker samples here.
    GraphCell(usize, usize),
    /// The rest of the GRAPH pane: toolbar and list. Fits the graph like the curves, but
    /// Delete there removes no marker samples.
    GraphTools(usize),
    /// The time strip under the cells. A press there leaves the clicked cell as it was
    /// (`settle_cell_focus`), so this never stays the target.
    GraphStrip(usize),
    NamedMarkers(usize),
    UnlabeledMarkers(usize),
    Comments,
    Editors,
    Workspace,
}

impl Target {
    /// Somewhere in GRAPH of this view.
    pub(crate) fn graph(self) -> Option<usize> {
        match self {
            Self::Graph(slot, _) | Self::GraphCell(slot, _) | Self::GraphTools(slot) | Self::GraphStrip(slot) => Some(slot),
            _ => None,
        }
    }
    /// A cell of GRAPH: view, cell.
    pub(crate) fn cell(self) -> Option<(usize, usize)> {
        match self {
            Self::Graph(slot, at) | Self::GraphCell(slot, at) => Some((slot, at)),
            _ => None,
        }
    }
}

/// The GRAPH cell of the last click, with what it is: places change, the click does not.
#[derive(Clone, Debug)]
pub(in crate::app) struct ClickedCell {
    slot: usize,
    file_id: usize,
    at: usize,
    cell: Option<crate::model::graph_cells::Cell>,
    /// On its curves, not its name row or a device cell (`Target::Graph`).
    curves: bool,
}

impl ClickedCell {
    fn target(&self) -> Target {
        if self.curves { Target::Graph(self.slot, self.at) } else { Target::GraphCell(self.slot, self.at) }
    }

    fn same_cell(&self, other: &Self) -> bool {
        self.slot == other.slot && self.file_id == other.file_id && self.cell == other.cell
    }
}

#[derive(Clone)]
struct Region {
    rect: egui::Rect,
    layer: egui::LayerId,
    target: Target,
}

#[derive(Clone, Default)]
struct Focus {
    target: Option<Target>,
    regions: Vec<Region>,
    /// Regions of the frame before: what a click arriving now is on, before anything is drawn.
    last: Vec<Region>,
    /// The cell under this press before loading or layout changes can replace it.
    pressed_cell: Option<ClickedCell>,
    blocked: bool,
}

fn id() -> egui::Id { egui::Id::new("clicked_shortcut_focus") }

/// egui's wants_keyboard_input also includes buttons and menu items.
pub(crate) fn text_input_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused()).is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some())
}

fn input_priority(ctx: &egui::Context) -> bool {
    text_input_focused(ctx) || crate::ui::explorer::menu::is_open(ctx) || ctx.memory(|m| m.any_popup_open()) || ctx.input(|i| {
        !i.focused || i.key_down(Key::M) || i.events.iter().any(|event| matches!(event,
            egui::Event::Key { key: Key::M, pressed: true, modifiers, .. } if modifiers.is_none()))
    })
}

/// Keep priority from before widgets consume a key, dismiss a popup, or end an edit.
pub(crate) fn begin_frame(ctx: &egui::Context, blocked: bool, initial: Target) {
    let blocked = blocked || input_priority(ctx);
    ctx.data_mut(|data| {
        let focus = data.get_temp_mut_or_default::<Focus>(id());
        focus.target.get_or_insert(initial);
        focus.last = std::mem::take(&mut focus.regions);
        focus.pressed_cell = None;
        focus.blocked = blocked;
    });
}

/// Register only the drawn region. Later, more specific regions override their pane.
/// Layer identity prevents clicks on an overlying window from reaching a pane below it.
pub(crate) fn region(ui: &egui::Ui, rect: egui::Rect, target: Target) {
    if rect.is_positive() {
        ui.ctx().data_mut(|data| data.get_temp_mut_or_default::<Focus>(id()).regions.push(Region {
            rect, layer: ui.layer_id(), target,
        }));
    }
}

/// The click's own coordinates, not the pointer's latest (possibly hover-only) position.
fn clicked_at(ctx: &egui::Context) -> Option<(egui::Pos2, Option<egui::LayerId>)> {
    let pos = ctx.input(|i| i.events.iter().rev().find_map(|event| match event {
        egui::Event::PointerButton { pos, pressed: true, .. } => Some(*pos),
        _ => None,
    }))?;
    Some((pos, ctx.layer_id_at(pos)))
}

/// Hand the keys to a region that is on screen, e.g. when a box over it closes.
pub(crate) fn give(ctx: &egui::Context, target: Target) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Focus>(id()).target = Some(target));
}

fn hit(regions: &[Region], pos: egui::Pos2, layer: Option<egui::LayerId>) -> Target {
    regions.iter().rev().find(|r| Some(r.layer) == layer && r.rect.contains(pos)).map_or(Target::Blocked, |r| r.target)
}

/// Before drawing, hit the regions the user saw. After drawing, also check the new regions.
fn click_target(ctx: &egui::Context, pos: egui::Pos2, layer: Option<egui::LayerId>) -> (Target, Option<ClickedCell>) {
    ctx.data_mut(|data| {
        let focus = data.get_temp_mut_or_default::<Focus>(id());
        let regions = if focus.regions.is_empty() { &focus.last } else { &focus.regions };
        (hit(regions, pos, layer), focus.pressed_cell.clone())
    })
}

pub(crate) fn finish_frame(ctx: &egui::Context) {
    let click = clicked_at(ctx);
    let focused = ctx.input(|i| i.focused);
    ctx.data_mut(|data| {
        let focus = data.get_temp_mut_or_default::<Focus>(id());
        if !focused {
            focus.target = Some(Target::Blocked);
        } else if let Some((pos, layer)) = click {
            focus.target = Some(hit(&focus.regions, pos, layer));
        } else if focus.target.is_some_and(|target| target != Target::Blocked
            && !focus.regions.iter().any(|r| r.target == target)) {
            // A closed or hidden pane cannot retain destructive keyboard shortcuts. A cell that went
            // away leaves the rest of its pane, where only the graph's own keys act.
            let pane = focus.target.and_then(Target::graph).map(Target::GraphTools);
            focus.target = pane.filter(|pane| focus.regions.iter().any(|r| r.target == *pane)).or(Some(Target::Blocked));
        }
    });
}

pub(crate) fn target(ctx: &egui::Context) -> Target {
    ctx.data(|data| data.get_temp::<Focus>(id()).and_then(|focus| focus.target)).unwrap_or_default()
}

pub(crate) fn keys_blocked(ctx: &egui::Context) -> bool {
    input_priority(ctx) || ctx.data(|data| data.get_temp::<Focus>(id()).is_some_and(|focus| focus.blocked))
}

pub(in crate::app) fn select_visible(view: &mut View, options: &SceneOptions) {
    let Some(data) = view.data.as_deref() else { return; };
    let rect = view.scene_rect;
    if !rect.is_positive() { return; }
    let markers: Vec<_> = if view.shown[0] || !view.has_overlays() {
        // Project with no selected exceptions to the Unlabeled switch.
        scene::project_markers(&view.cam.view(rect), data, view.pb.frame, options, &Default::default())
            .into_iter().filter(|p| rect.contains(p.pos)).map(|p| p.marker).collect()
    } else {
        Vec::new()
    };
    // Projection visits file order. Keep the current Pattern target if still eligible.
    let primary = view.primary.filter(|p| markers.binary_search(p).is_ok()).or(markers.first().copied());
    view.select_many(markers, primary, false);
}

impl TakViewerApp {
    fn cell_at(&self, focus: Target) -> Option<ClickedCell> {
        let (slot, at) = focus.cell()?;
        let view = &self.views[slot];
        Some(ClickedCell {
            slot, at, file_id: view.file_id,
            cell: view.graph.drawn_cell(at).cloned(),
            curves: matches!(focus, Target::Graph(..)),
        })
    }

    pub(in crate::app) fn remember_graph_press(&self, ctx: &egui::Context) {
        if let Some((pos, layer)) = clicked_at(ctx) {
            let (focus, _) = click_target(ctx, pos, layer);
            if let Some(cell) = self.cell_at(focus) {
                ctx.data_mut(|data| data.get_temp_mut_or_default::<Focus>(id()).pressed_cell = Some(cell));
            }
        }
    }

    /// Where the clicked cell is now; none when it is gone.
    fn cell_now(&self, clicked: &ClickedCell) -> Option<ClickedCell> {
        let view = &self.views[clicked.slot];
        if view.file_id != clicked.file_id { return None; }
        let Some(layout) = &view.graph.layout else { return Some(clicked.clone()) };
        let Some(cell) = &clicked.cell else {
            return layout.cells.get(clicked.at)?.as_ref().map(|_| clicked.clone());
        };
        let mut old = vec![None; clicked.at + 1];
        old[clicked.at] = Some(cell.clone());
        let at = crate::model::graph_cells::moved(&old, &layout.cells).iter().position(Option::is_some)?;
        Some(ClickedCell { at, cell: layout.cells[at].clone(), ..clicked.clone() })
    }

    /// What a press on the time strip stands for: the cell clicked last in this view, else one
    /// that follows the selection. So it never allows an edit that a click in that cell would not.
    fn strip_cell(&self, slot: usize) -> Option<ClickedCell> {
        if let Some(cell) = self.last_cell[slot].as_ref().and_then(|cell| self.cell_now(cell)) { return Some(cell); }
        let view = &self.views[slot];
        let (at, cell) = view.graph.following_cell()?;
        Some(ClickedCell { slot, file_id: view.file_id, at, cell: Some(cell.clone()), curves: true })
    }

    /// The clicked cell keeps the keys wherever it is now. Gone (closed, replaced, another
    /// arrangement or file) → the rest of GRAPH has them, never the cell that took its place.
    /// After `finish_frame` a click of this frame is noted here.
    pub(in crate::app) fn settle_cell_focus(&mut self, ctx: &egui::Context, drawn: bool) {
        for slot in 0..MAX_VIEWS {
            self.last_cell[slot] = self.last_cell[slot].as_ref().and_then(|cell| self.cell_now(cell));
        }
        let focus = target(ctx);
        if let Target::GraphStrip(slot) = focus {
            self.clicked_cell = self.strip_cell(slot);
            return give(ctx, self.clicked_cell.as_ref().map_or(Target::GraphTools(slot), ClickedCell::target));
        }
        let Some((slot, _)) = focus.cell() else { return self.clicked_cell = None };
        if let Some((pos, layer)) = drawn.then(|| clicked_at(ctx)).flatten() {
            let (_, before) = click_target(ctx, pos, layer);
            let now = self.cell_at(focus);
            self.clicked_cell = before.filter(|cell| cell.slot == slot && cell.cell.is_some()
                && now.as_ref().is_none_or(|now| !cell.same_cell(now))).or(now);
            self.last_cell[slot] = self.clicked_cell.clone();
        }
        self.clicked_cell = self.clicked_cell.as_ref().filter(|c| c.slot == slot).and_then(|c| self.cell_now(c));
        let now = self.clicked_cell.as_ref().map_or(Target::GraphTools(slot), ClickedCell::target);
        if now != focus { give(ctx, now); }
    }

    /// After a click in a GRAPH cell, keys that change marker samples or write a Comment act only
    /// while that cell shows exactly the selected markers: what is edited is what was clicked.
    /// Otherwise says which marker is selected and returns true. Elsewhere always false.
    pub(in crate::app) fn edit_key_refused(&mut self, ctx: &egui::Context, action: &str) -> bool {
        let (clicked, changed) = if let Some((pos, layer)) = clicked_at(ctx) {
            let (focus, before) = click_target(ctx, pos, layer);
            let now = match focus {
                Target::GraphStrip(slot) => self.strip_cell(slot),
                _ => self.cell_at(focus),
            };
            let changed = before.as_ref().is_some_and(|before| now.as_ref().is_none_or(|now| !before.same_cell(now)));
            (now.or(before), changed)
        } else {
            self.settle_cell_focus(ctx, false);
            (self.clicked_cell.clone(), false)
        };
        let Some(clicked) = clicked else { return false };
        let view = &self.views[self.active];
        let cell = clicked.cell.as_ref().filter(|&cell| !changed && clicked.slot == self.active
            && clicked.file_id == view.file_id && view.graph.drawn_cell(clicked.at) == Some(cell));
        let reason = match cell.and_then(|cell| crate::app::graphs::conveniences::cell_markers(view, cell)) {
            None => "누른 그래프의 마커를 확인할 수 없어 바꾸지 않았어요.",
            Some(shown) if shown != view.selected => "누른 그래프의 마커와 달라서 바꾸지 않았어요.",
            Some(_) => return false,
        };
        let names: Vec<_> = view.ordered_selection().iter().filter_map(|&m| view.data.as_ref()?.markers.get(m)).map(|m| m.name.as_str()).collect();
        let selected = match names.len() {
            0 => "선택한 마커가 없어요.".to_owned(),
            1..=3 => format!("선택한 마커: {}.", names.join(", ")),
            n => format!("선택한 마커: {} 외 {}개.", names[..3].join(", "), n - 3),
        };
        let note = (format!("{action} · {selected} {reason}"), ctx.input(|i| i.time));
        self.pending_graph_refusal = Some(note.clone());
        self.takm_note = Some(note);
        ctx.request_repaint();
        true
    }

    /// Called after list keys: Comments and OPEN EDITORS consume their own Delete/Esc first.
    pub(in crate::app) fn marker_focus_keys(&mut self, ctx: &egui::Context) {
        if keys_blocked(ctx) || self.capture.is_some() || self.dirty_prompt.is_some()
            || self.hold.is_some() || self.comment_edit.is_some() {
            return;
        }
        let focus = target(ctx);
        let list = match focus {
            Target::NamedMarkers(slot) => Some((slot, crate::ui::labeling::MarkerList::Named)),
            Target::UnlabeledMarkers(slot) => Some((slot, crate::ui::labeling::MarkerList::Unlabeled)),
            _ => None,
        };
        if let Target::Scene(slot) = focus {
            if exact_key(ctx, Key::A, true, false, false) && self.open_views().contains(&slot) {
                select_visible(&mut self.views[slot], &self.settings.scene);
                self.views[slot].link_labeling_to_scene(self.settings.labeling_link);
                ctx.request_repaint();
            }
        } else if let Some((slot, list)) = list {
            if exact_key(ctx, Key::A, true, false, false) && self.open_views().contains(&slot) {
                self.labeling_select_all(ctx, slot, list);
            }
        }
        if !matches!(focus, Target::Comments | Target::Editors | Target::Workspace)
            && exact_key(ctx, Key::Delete, false, false, false) && !self.edit_key_refused(ctx, "Delete") {
            let slot = match focus {
                Target::Markers(slot) | Target::Scene(slot) | Target::Graph(slot, _) | Target::NamedMarkers(slot) | Target::UnlabeledMarkers(slot) => Some(slot),
                _ => None,
            };
            if focus.graph().is_some_and(|slot| !matches!(focus, Target::Graph(..)) && !self.views[slot].selected.is_empty()) {
                self.takm_note = Some(("Delete · 지우지 않았어요. 지울 마커를 3D, 마커 목록이나 곡선에서 누른 다음 지워 주세요.".to_owned(), ctx.input(|i| i.time)));
            }
            if let Some(slot) = slot.filter(|slot| self.open_views().contains(slot)
                && self.views[*slot].picked.is_none()) {
                self.request_marker_delete(ctx, slot);
            }
        }
        // An editing list consumes Esc first. Else preserve the existing range-first rule.
        if !self.explorer.is_renaming(ctx.cumulative_pass_nr()) {
            if !self.view_picks.is_empty() && exact_key(ctx, Key::Escape, false, false, false) {
                self.log_action("view_tag_pick", "Cleared view tag picks", || serde_json::Value::Null);
                self.view_picks.clear();
            } else if focus != Target::Workspace && exact_key(ctx, Key::Escape, false, false, false) {
                let view = &mut self.views[self.active];
                if view.range.is_some() { view.range = None; }
                else { view.clear_selection(); view.picked = None; }
            }
        }
    }
}
