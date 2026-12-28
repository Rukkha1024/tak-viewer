//! What the keys act on after a click: where the clicked GRAPH cell is now, which edits it refuses and
//! the marker keys. The clicked region itself is in `ui/key_focus.rs`.
use crate::app::*;
use crate::ui::key_focus::{give, keys_blocked, last_press, note_press, target, ClickedCell, Target};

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
    pub(in crate::app) fn select_visible_linked(&mut self, slot: usize) {
        select_visible(&mut self.views[slot], &self.settings.scene);
        self.views[slot].link_labeling_to_scene(self.settings.labeling_link);
    }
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
        if let Some(cell) = last_press(ctx).and_then(|(focus, _)| self.cell_at(focus)) { note_press(ctx, cell); }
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
        if let Some((_, before)) = drawn.then(|| last_press(ctx)).flatten() {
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
        let (clicked, changed) = if let Some((focus, before)) = last_press(ctx) {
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
        let reason = match cell.and_then(|cell| crate::app::graphs::pane::cell_markers(view, cell)) {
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
            if let Some(stroke) = exact_key(ctx, Key::A, true, false, false).filter(|_| self.open_views().contains(&slot)) {
                self.select_visible_linked(slot);
                self.remember_view_source(slot, "selection", stroke.source());
                ctx.request_repaint();
            }
        } else if let Some((slot, list)) = list {
            if let Some(stroke) = exact_key(ctx, Key::A, true, false, false).filter(|_| self.open_views().contains(&slot)) {
                self.with_source(stroke.source(), |app| app.labeling_select_all(ctx, slot, list));
            }
        }
        if let Some(stroke) = (!matches!(focus, Target::Comments | Target::Editors | Target::Workspace))
            .then(|| exact_key(ctx, Key::Delete, false, false, false)).flatten().filter(|_| !self.edit_key_refused(ctx, "Delete")) {
            let slot = match focus {
                Target::Markers(slot) | Target::PlaybackBand(slot) | Target::Scene(slot) | Target::Graph(slot, _) | Target::NamedMarkers(slot) | Target::UnlabeledMarkers(slot) => Some(slot),
                _ => None,
            };
            if focus.graph().is_some_and(|slot| !matches!(focus, Target::Graph(..)) && !self.views[slot].selected.is_empty()) {
                self.takm_note = Some(("Delete · 지우지 않았어요. 지울 마커를 3D, 마커 목록이나 곡선에서 누른 다음 지워 주세요.".to_owned(), ctx.input(|i| i.time)));
            }
            if let Some(slot) = slot.filter(|slot| self.open_views().contains(slot)
                && self.views[*slot].picked.is_none()) {
                self.with_source(stroke.source(), |app| app.request_marker_delete(ctx, slot));
            }
        }
        // An editing list consumes Esc first. Else preserve the existing range-first rule.
        if !self.explorer.is_renaming(ctx.cumulative_pass_nr()) {
            if let Some(stroke) = (!self.view_picks.is_empty()).then(|| exact_key(ctx, Key::Escape, false, false, false)).flatten() {
                self.log_action_from(stroke.source(), "view_tag_pick", "Cleared view tag picks", || serde_json::Value::Null);
                self.view_picks.clear();
            } else if let Some(stroke) = (focus != Target::Workspace).then(|| exact_key(ctx, Key::Escape, false, false, false)).flatten() {
                let part = if self.views[self.active].range.is_some() { "range" } else { "selection" };
                self.remember_view_source(self.active, part, stroke.source());
                let view = &mut self.views[self.active];
                if view.range.is_some() { view.range = None; }
                else { view.clear_selection(); view.picked = None; }
            }
        }
    }
}
